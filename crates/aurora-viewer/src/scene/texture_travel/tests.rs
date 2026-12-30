use super::super::tests::{RefreshBench, Slots, entry, file, textured};
use super::*;

const GRID: &str = "a grid";
const HERE: RegionHandle = 256_000 << 32 | 256_000;
const THERE: RegionHandle = 256_256 << 32 | 256_000;
const ELSEWHERE: RegionHandle = 300_032 << 32 | 256_000;
const ONLINE: Option<&str> = Some("https://offline.invalid/");
const NOW: Duration = Duration::ZERO;

/// Heavy enough to have a first picture, two levels coarser.
const HEAVY: u32 = 200_000;

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

/// A texture of the list of a place, which weighs so much on the card.
fn shown(n: u128, level: u8, bytes: u32) -> Shown {
    Shown {
        id: n,
        level,
        bytes,
        side: 200,
        worn: false,
    }
}

/// One who goes from place to place: a cache of their own, the slots of a
/// card, and a clock.
struct Traveller {
    b: RefreshBench,
    slots: Slots,
    now: Instant,
}

impl Traveller {
    fn new() -> Self {
        let mut b = RefreshBench::with_pack();
        std::fs::create_dir_all(b.dir.join("objects")).expect("folder");
        b.s.enter_grid(GRID, false);
        b.s.stats.target_bytes = 1 << 30;
        let mut slots = Slots::default();
        slots.left = (100..200).collect();
        Self {
            b,
            slots,
            now: Instant::now(),
        }
    }

    /// The disk has the list of what that region showed.
    fn knows(&self, region: RegionHandle, all: &[Shown]) {
        let (place, file) = place(GRID, &self.b.dir, region).expect("a grid");
        let mut visit = Visit::begin(&place, None, self.now);
        visit.look(self.now + Duration::from_secs(70), all.iter().copied());
        crate::cache::write(&file, &visit.to_keep().expect("a long visit")).expect("written");
    }

    /// What the disk has of a region, once a worker has written it.
    fn list(&self, region: RegionHandle) -> Vec<Ask> {
        let (place, file) = place(GRID, &self.b.dir, region).expect("a grid");
        let until = Instant::now() + Duration::from_secs(60);
        loop {
            // (a file is there, empty, a moment before it is written, and the
            // tests take what is not sealed as it is: only a whole one counts)
            if let Ok((kept, _)) = crate::cache::read_versioned(&file) {
                let ahead = Ahead::new(&place, &kept, 1 << 30, self.now, |_| None);
                return ahead.expect("a list").asks().to_vec();
            }
            assert!(Instant::now() < until, "never written");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn travels(&mut self, step: Travel) {
        self.b.s.travels(step, &self.b.jobs, self.now);
    }

    /// A frame, so long after the one before.
    fn frame(&mut self, later: Duration) {
        self.now += later;
        let room = Room {
            slots: self.slots.left.len(),
            bytes: 0,
        };
        self.b.s.travel_on(&mut self.slots, &self.b.jobs, room, self.now);
    }

    /// Frames, until a worker has brought what they wait for.
    fn until(&mut self, done: impl Fn(&Places) -> bool) {
        let until = Instant::now() + Duration::from_secs(60);
        while !done(&self.b.s.places) {
            assert!(Instant::now() < until, "it never comes");
            self.frame(NOW);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// A teleport to there is asked for, and its textures begin to be held.
    fn heads_for(&mut self, region: RegionHandle) {
        self.travels(Travel::Asked(Some(region)));
        self.until(|places| places.next.is_none() && places.reading.is_none());
        self.frame(NOW);
    }

    /// The streamer goes on, with a network, until the workers have no more to
    /// do. The pictures that went to the card, in their order.
    fn loads(&mut self) -> Vec<(u128, u8)> {
        let mut pictures = Vec::new();
        for _ in 0..20 {
            self.b.cache().written();
            self.b.s.update(&self.b.jobs, &self.b.fetcher, ONLINE);
            let made = |e: &Entry| e.decoding || e.cache_state == 1;
            if !self.b.s.entries.values().any(made) {
                return pictures;
            }
            while self.b.s.entries.values().any(made) {
                let result = self.b.finished();
                self.b.s.on_job(result);
            }
            let copied = self.b.copied().into_iter();
            pictures.extend(copied.map(|(id, level)| (id.as_u128(), level)));
        }
        panic!("again and again: {pictures:?}");
    }

    fn entry(&mut self, n: u128) -> &mut Entry {
        self.b.s.entries.get_mut(&id(n)).expect("known")
    }

    /// The users of these textures, and the level held of each.
    fn held<const N: usize>(&self, all: [u128; N]) -> [(u32, Option<u8>); N] {
        all.map(|n| {
            let e = self.b.s.entries.get(&id(n));
            e.map_or((0, None), |e| (e.refs, e.held_level()))
        })
    }
}

#[test]
fn what_a_place_showed_is_on_the_card_before_the_arrival() {
    let mut t = Traveller::new();
    t.knows(THERE, &[shown(1, 0, HEAVY), shown(2, 1, HEAVY), shown(3, 0, 100)]);
    (1..=3).for_each(|n| t.b.keep(id(n), 128, 0, b"file"));
    t.b.one_worker();
    t.heads_for(THERE);
    assert_eq!(t.held([1, 2, 3]), [(1, Some(2)), (1, Some(3)), (1, Some(0))]);
    // each shows something before any is made finer
    assert_eq!(t.loads(), [(3, 0), (1, 2), (2, 3), (1, 0), (2, 1)]);
    assert_eq!(t.held([1, 2, 3]), [(1, Some(0)), (1, Some(1)), (1, Some(0))]);
    // it stays so, and nobody waits for it
    t.b.s.recompute_wants();
    assert_eq!([1, 2, 3].map(|n| t.entry(n).want), [0, 1, 0]);
    assert_eq!((t.b.s.pending_in_view(), t.b.s.stuck(9).len()), (0, 0));
    assert_eq!(t.loads(), []);

    t.travels(Travel::Granted(THERE));
    t.travels(Travel::Arrived(THERE));
    let slot = t.entry(1).slot;
    assert_eq!(t.b.s.acquire_in(&mut t.slots, id(1), TexSource::Asset), slot);
    t.frame(Duration::from_secs(9));
    assert_eq!(t.held([1, 2, 3]), [(2, Some(0)), (1, Some(1)), (1, Some(0))]);
    t.frame(Duration::from_secs(2));
    assert_eq!(t.held([1, 2, 3]), [(1, None), (0, None), (0, None)]);
    assert!(t.b.s.places.trip.is_none());
    // they leave as what nothing uses any more does
    assert_eq!(t.b.s.unused.len(), 2);
}

#[test]
fn nothing_is_downloaded_before_the_arrival() {
    let mut t = Traveller::new();
    t.knows(THERE, &[shown(1, 0, 100), shown(2, 0, 100), shown(3, 0, 100)]);
    // the disk has nothing of the first one, a coarser record of the second
    // one, and the first bytes of the third one
    t.b.keep(id(2), 128, 2, b"file");
    let file = textured(128);
    t.b.cache().keep_file(id(3), &file[..file.len() / 2], false);
    t.heads_for(THERE);
    assert_eq!(t.held([1, 2, 3]), [(1, Some(0)); 3]);
    let mut pictures = t.loads();
    pictures.sort_unstable();
    assert!(matches!(pictures[..], [(2, 2), (3, _)]), "{pictures:?}");
    assert_eq!(t.held([1, 2]), [(0, None), (1, Some(2))]);
    assert_eq!(t.held([3])[0].0, 1);
    t.b.s.recompute_wants();
    assert_eq!(t.loads(), []);
    assert!(t.b.s.entries.values().all(|e| !e.fetching));
    // the place shows them: they load as any other
    for n in 1..=3 {
        t.b.s.acquire_in(&mut t.slots, id(n), TexSource::Asset);
        t.b.s.note_usage(&id(n), 500.0);
    }
    t.loads();
    assert_eq!([1, 2, 3].map(|n| t.entry(n).fetching), [true; 3]);
}

#[test]
fn a_texture_in_use_too_is_loaded_as_the_screen_asks() {
    let mut t = Traveller::new();
    t.knows(THERE, &[shown(1, 0, 100)]);
    t.b.keep(id(1), 128, 1, b"file");
    // small on screen, here
    t.b.s.acquire_in(&mut t.slots, id(1), TexSource::Asset);
    t.b.s.note_usage(&id(1), 16.0);
    assert_eq!(t.loads(), [(1, 3)]);
    t.heads_for(THERE);
    assert_eq!(t.held([1]), [(2, Some(0))]);
    // the disk has it finer, not as fine as there: it does not download the rest
    assert_eq!(t.loads(), [(1, 1)]);
    t.b.s.recompute_wants();
    assert_eq!(t.loads(), []);
    assert_eq!((t.entry(1).fetching, t.held([1])), (false, [(2, Some(1))]));
    // let go, it stays as it is
    t.b.s.unhold(&id(1));
    assert_eq!((t.held([1]), t.entry(1).want), ([(1, None)], 3));
}

#[test]
fn what_a_place_showed_is_loaded_ahead_even_if_nothing_shows_it_here() {
    let mut t = Traveller::new();
    t.knows(THERE, &[shown(1, 0, 100)]);
    t.b.keep(id(1), 128, 0, b"file");
    t.b.s.acquire_in(&mut t.slots, id(1), TexSource::Asset);
    // (something else is being decoded)
    t.b.s.decodes = 1;
    assert_eq!(t.loads(), []);
    assert!(t.entry(1).waits);
    t.heads_for(THERE);
    assert!(!t.entry(1).waits);
    assert_eq!(t.loads(), [(1, 0)]);
}

#[test]
fn what_has_not_come_at_the_arrival_is_let_go() {
    let mut t = Traveller::new();
    t.knows(THERE, &[shown(1, 0, HEAVY), shown(2, 0, HEAVY), shown(3, 0, HEAVY)]);
    t.heads_for(THERE);
    t.entry(1).decoded = Some(0);
    t.entry(2).decoded = Some(2);
    t.travels(Travel::Arrived(THERE));
    t.frame(NOW);
    assert_eq!(t.held([1, 2, 3]), [(1, Some(0)), (1, Some(2)), (0, None)]);
    assert_eq!(t.entry(2).want, 2, "no finer one is loaded for it");
    t.frame(Duration::from_secs(11));
    assert_eq!(t.held([1, 2, 3]), [(0, None); 3]);
}

#[test]
fn a_teleport_that_fails_keeps_them_for_the_next_try() {
    let mut t = Traveller::new();
    t.knows(THERE, &[shown(1, 0, 100), shown(2, 0, 100)]);
    let all_there = |t: &mut Traveller| (1..=2).for_each(|n| t.entry(n).decoded = Some(0));
    t.heads_for(THERE);
    all_there(&mut t);
    t.travels(Travel::Refused);
    t.frame(Duration::from_secs(29));
    assert_eq!(t.held([1, 2]), [(1, Some(0)); 2]);
    // tried again: the same textures, held once
    t.heads_for(THERE);
    t.frame(NOW);
    assert_eq!(t.held([1, 2]), [(1, Some(0)); 2]);
    t.travels(Travel::Refused);
    t.frame(Duration::from_secs(31));
    assert_eq!(t.held([1, 2]), [(0, None); 2]);

    // the place one stays in misses the memory
    t.heads_for(THERE);
    assert_eq!(t.held([1, 2]), [(1, Some(0)); 2]);
    (t.b.s.share, t.b.s.foreground.stage) = (None, Recovery::Guard);
    t.travels(Travel::Refused);
    t.frame(NOW);
    assert_eq!(t.held([1, 2]), [(0, None); 2]);
    // and nothing is loaded ahead meanwhile
    t.travels(Travel::Asked(Some(THERE)));
    t.frame(NOW);
    assert!(t.b.s.places.next.is_some() && t.b.s.places.reading.is_none());
}

#[test]
fn a_change_of_mind_holds_the_textures_of_the_new_place_only() {
    let mut t = Traveller::new();
    t.knows(THERE, &[shown(1, 0, 100), shown(2, 0, 100)]);
    t.knows(ELSEWHERE, &[shown(2, 1, 100), shown(3, 0, 100)]);
    t.heads_for(THERE);
    // (asked again for the same place: nothing new)
    t.travels(Travel::Asked(Some(THERE)));
    assert!(t.b.s.places.next.is_none());
    t.heads_for(ELSEWHERE);
    t.frame(NOW);
    assert_eq!(t.held([1, 2, 3]), [(0, None), (1, Some(1)), (1, Some(0))]);
    // it ends in yet another place
    t.travels(Travel::Arrived(HERE));
    t.frame(NOW);
    assert_eq!(t.held([1, 2, 3]), [(0, None); 3]);
}

#[test]
fn a_shortage_of_memory_lets_go_of_everything() {
    let mut t = Traveller::new();
    t.knows(THERE, &[shown(1, 0, 100)]);
    t.heads_for(THERE);
    t.entry(1).decoded = Some(0);
    (t.b.s.share, t.b.s.foreground.stage) = (None, Recovery::Reclaim);
    t.frame(NOW);
    assert_eq!(t.held([1]), [(0, None)]);
}

/// A small card is short of memory nearly all the time.
#[test]
fn a_card_that_is_short_has_a_place_ahead_too_unless_the_screen_loses_too_much() {
    let mut t = Traveller::new();
    t.b.s.share = Some(Share::default());
    t.knows(THERE, &[shown(1, 0, 100), shown(2, 0, 100)]);
    // what is shown here would take twice what the card has for it
    for n in 101..=108 {
        let mut e = entry(Some(0), 900.0);
        e.slot = n as u32;
        e.sight.tell(900.0);
        t.b.s.entries.insert(id(n), e);
    }
    let card = fit::Card {
        target: 20 << 20,
        pages: 47 << 20,
        live: 42 << 20,
        usage: 0,
        budget: 0,
        refused: 0,
    };
    assert!(t.b.s.press_share(t.now, card) && !t.b.s.roomy());
    t.heads_for(THERE);
    assert_eq!(t.held([1, 2]), [(1, Some(0)); 2]);
    t.b.s.recompute_wants();
    assert_eq!([1, 101].map(|n| t.entry(n).want > 0), [false, true]);
    // their files turn out to be larger than all that the card has
    for n in [1, 2] {
        t.entry(n).info = Some(file(2048));
    }
    t.b.s.recompute_wants();
    t.frame(NOW);
    assert_eq!(t.held([1, 2]), [(0, None); 2]);
}

#[test]
fn a_frame_begins_a_few_and_leaves_slots_to_the_others() {
    let mut t = Traveller::new();
    let all: Vec<Shown> = (1..=1200).map(|n| shown(n, 0, 100)).collect();
    t.knows(THERE, &all);
    t.slots.left = (100..1200).collect();
    t.heads_for(THERE);
    let mut known = vec![t.b.s.entries.len()];
    for _ in 0..3 {
        t.frame(NOW);
        known.push(t.b.s.entries.len());
    }
    // (`until` may have seen the first ones already)
    assert!(known[0] == 500 || known[0] == 1000, "{known:?}");
    assert_eq!(known[2..], [1100, 1100], "all the slots that it was given");
}

#[test]
fn what_a_place_shows_is_written_when_it_is_left() {
    let mut t = Traveller::new();
    t.travels(Travel::Arrived(HERE));
    t.until(|places| places.here.as_ref().is_some_and(|here| here.visit.is_some()));
    for n in 1..=6 {
        let mut e = entry(Some(1), 0.0);
        (e.want, e.seen_px) = (1, 100.0 * n as f32);
        t.b.s.entries.insert(id(n), e);
    }
    // an image of the interface, one that nothing uses, a shape
    t.b.s.ui_wanted.insert(id(4));
    t.entry(5).refs = 0;
    t.entry(6).keep_pixels = true;
    t.b.s.look_around(t.now + Duration::from_secs(70));
    // (a teleport inside the region changes nothing)
    t.travels(Travel::Asked(Some(HERE)));
    t.travels(Travel::Arrived(HERE));
    assert!(t.b.s.places.next.is_none());
    // on foot
    t.travels(Travel::Arrived(THERE));
    let mut list = t.list(HERE);
    list.sort_unstable_by_key(|ask| ask.id);
    let list: Vec<(u128, u8, u16)> = list.iter().map(|ask| (ask.id, ask.level, ask.side)).collect();
    assert_eq!(list, [(1, 1, 100), (2, 1, 200), (3, 1, 300)]);
    // the way back: what is still on the card is held too (and what is not
    // begins two levels coarser)
    let e = t.entry(3);
    (e.decoded, e.info) = (None, Some(file(1024)));
    t.heads_for(HERE);
    assert_eq!(t.held([1, 2, 3, 4]), [(2, Some(1)), (2, Some(1)), (2, Some(3)), (1, None)]);
    // and what it alone uses is not what the place in between shows
    t.until(|places| places.here.as_ref().is_some_and(|here| here.visit.is_some()));
    t.entry(1).refs = 1;
    t.entry(2).refs = 1;
    t.b.s.look_around(t.now + Duration::from_secs(70));
    t.b.s.leave_places(&t.b.jobs);
    let list: Vec<u128> = t.list(THERE).iter().map(|ask| ask.id).collect();
    assert_eq!(list, [3]);
    assert_eq!(t.held([1, 2, 3, 4]), [(0, None), (0, None), (1, None), (1, None)]);
    assert!(t.b.s.places.here.is_none() && t.b.s.places.trip.is_none());
}

/// A grid with a store of its own has no folder for the lists there: they are
/// in the one that all the grids share, which the cache makes.
#[test]
fn a_list_is_written_on_every_grid() {
    let mut t = Traveller::new();
    let store = t.b.dir.join("grids").join("ab");
    t.b.s.change_grid(store.clone(), &t.b.jobs);
    let (_, file) = place(GRID, &store, HERE).expect("a grid");
    assert_eq!(file, place(GRID, &t.b.dir, HERE).expect("a grid").1);
    let mut visit = Visit::begin(b"a place", None, t.now);
    visit.look(t.now + Duration::from_secs(70), [shown(1, 0, 100)]);
    let saved = Mutex::default();
    keep(&visit, &file, &saved);
    assert!(saved.into_inner().expect("a lock").is_some(), "written");
    assert!(file.is_file() && !store.join("objects").exists());
}

#[test]
fn a_list_of_a_moment_before_does_not_replace_the_newer_one() {
    let t = Traveller::new();
    let (place, file) = place(GRID, &t.b.dir, HERE).expect("a grid");
    let mut visit = Visit::begin(&place, None, t.now);
    visit.look(t.now + Duration::from_secs(20), [shown(1, 0, 100)]);
    let before = visit.clone();
    visit.look(t.now + Duration::from_secs(22), [shown(1, 0, 100), shown(2, 0, 100)]);
    let saved = Mutex::default();
    for visit in [visit, before] {
        keep(&visit, &file, &saved);
        assert_eq!(t.list(HERE).len(), 2);
    }
}

#[test]
fn the_demo_keeps_no_list() {
    let mut t = Traveller::new();
    t.knows(THERE, &[shown(1, 0, 100)]);
    t.b.s.enter_grid("demo", true);
    t.travels(Travel::Arrived(HERE));
    t.travels(Travel::Asked(Some(THERE)));
    t.frame(NOW);
    let places = &t.b.s.places;
    assert!(places.here.is_none() && places.reading.is_none() && places.next.is_none());
}

#[test]
fn what_comes_into_view_no_longer_waits_among_the_last() {
    let mut t = Traveller::new();
    t.knows(THERE, &[shown(1, 0, 100)]);
    t.b.keep(id(1), 128, 0, b"file");
    t.b.one_worker();
    // (nor does another thread come to the textures)
    t.b.jobs.without_texture_worker();
    t.heads_for(THERE);
    t.b.cache().settle();
    // (the only worker is busy)
    let go_on = t.b.keeps_busy();
    t.b.s.update(&t.b.jobs, &t.b.fetcher, ONLINE);
    let filed = |t: &Traveller| {
        let mut filed = None;
        let shop = t.b.s.shop.as_ref().expect("an update made it");
        let _ = shop.queue.revisit(|w| {
            filed = Some((w.turn.first, w.turn.pixels));
            Again::Keep {
                first: w.turn.first,
                pixels: w.turn.pixels,
                level: w.level,
            }
        });
        filed.expect("it waits")
    };
    assert_eq!(filed(&t), (false, 0.0));
    t.b.s.acquire_in(&mut t.slots, id(1), TexSource::Asset);
    t.b.s.note_usage(&id(1), 300.0);
    t.b.s.update(&t.b.jobs, &t.b.fetcher, ONLINE);
    assert_eq!(filed(&t), (true, 300.0));
    drop(go_on);
    assert_eq!(t.loads(), [(1, 0)]);
}

#[test]
fn a_place_has_a_list_of_its_own_on_each_grid() {
    let dir = Path::new("cache");
    let file = |grid, region| place(grid, dir, region).map(|(_, file)| file);
    let of = |grid| file(grid, HERE).expect("a grid");
    assert_eq!(of("one"), of("one"));
    assert_ne!(of("one"), of("two"));
    assert_ne!(Some(of("one")), file("one", THERE));
    assert_eq!(file("", HERE), None);
}
