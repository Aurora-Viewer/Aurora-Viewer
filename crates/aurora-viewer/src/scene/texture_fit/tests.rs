use super::super::tests::{RefreshBench, Slots, entry, file, pressed};
use super::*;
use aurora_render::texture_costs::TEXELS;

const MB: u64 = 1 << 20;

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

fn bake() -> TexSource {
    TexSource::Bake { url: String::new() }
}

/// A texture of `side` pixels, this level of it on the card.
fn texture(n: u128, side: u32, decoded: Option<u8>) -> (u128, Entry) {
    let e = Entry {
        slot: n as u32 + 10,
        info: Some(file(side)),
        gpu_size: decoded.map_or((0, 0), |level| (side >> level, side >> level)),
        ..entry(decoded, 0.0)
    };
    (n, e)
}

/// They have a share, whatever `AURORA_TEXTURE_SHARE` says.
fn streamer(entries: Vec<(u128, Entry)>) -> TextureStreamer {
    let mut s = pressed(0, entries);
    s.share = Some(Share::default());
    s.follow_growth = true;
    s
}

fn on_card(s: &TextureStreamer) -> u64 {
    s.entries.values().filter_map(|e| Some(bytes_at(e, e.decoded?, s.bc7))).sum()
}

fn card(s: &TextureStreamer, target: u64) -> Card {
    let live = on_card(s);
    Card {
        target,
        pages: live / 9 * 10,
        live,
        usage: 0,
        budget: 0,
        refused: 0,
    }
}

/// The card is read: the textures may take `target` bytes of it.
fn read(s: &mut TextureStreamer, now: Instant, target: u64) -> bool {
    s.press_share(now, card(s, target))
}

/// 64 textures of 1024 pixels, whole on the card: 341 MB. Each is shown a
/// little larger than the one before, from 53 to 2082 pixels.
fn crowded() -> TextureStreamer {
    let mut s = streamer((1..=64).map(|n| texture(n, 1024, Some(0))).collect());
    for n in 1..=64 {
        s.note_scenery_usage(&id(n), 50.0 * 1.06f32.powi(n as i32));
    }
    s
}

/// Numbers, the same ones at each run.
struct Draw(u64);

impl Draw {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) % n
    }

    /// A texture of any kind, in any state.
    fn texture(&mut self, n: u128) -> (u128, Entry) {
        let side = 64 << self.below(6);
        let level = self.below(4) as u8;
        let (n, mut e) = texture(n, side, (self.below(3) > 0).then_some(level));
        if e.decoded.is_none() && self.below(2) == 0 {
            e.info = None;
        }
        if self.below(2) == 0 {
            e.gpu_format = TexelFormat::Bc7;
        }
        match self.below(10) {
            0 | 1 => e.source = bake(),
            2 => (e.source, e.urgent) = (bake(), true),
            3 => e.urgent = true,
            4 => e.keep_pixels = true,
            5 => e.refs = 0,
            6 => e.decoding = true,
            _ => {}
        }
        (n, e)
    }

    /// Something shows it, or nothing does.
    fn note(&mut self, s: &mut TextureStreamer, id: &Uuid) {
        let px = 4.0 * 1000f32.powf(self.below(1000) as f32 / 1000.0);
        match self.below(9) {
            0 => s.note_remote_usage(id, px),
            1 => s.note_usage_fixed(id, px),
            2 => s.note_usage_boosted(id, px),
            3 => s.note_usage_away(id, px),
            4 | 5 => {}
            _ => s.note_scenery_usage(id, px),
        }
    }
}

/// What is wanted of each texture, what is to be lowered, and what is told of
/// them all.
fn told(s: &TextureStreamer) -> Vec<String> {
    let each = |(id, e): (&Uuid, &Entry)| format!("{id}: {} {} {:?} {}", e.want, e.seen_px, e.limit(), e.queued);
    let mut all: Vec<String> = s.entries.iter().map(each).collect();
    all.sort_unstable();
    all.extend(s.reductions.iter().map(|r| format!("{} to {}, {} bytes", r.id, r.keep, r.held)));
    all.push(format!("{:?}, {} in view to come", s.counts, s.pending_in_view));
    all.push(format!("{} to lower, pressure {}", s.to_lower, s.stats.pressure));
    let holds = [s.roomy(), s.follows(), s.may_hold(), s.boosts(), s.guarding_memory()];
    all.push(format!("{holds:?}"));
    all
}

fn same(a: &TextureStreamer, b: &TextureStreamer, when: &str) {
    let (a, b) = (told(a), told(b));
    for (a, b) in a.iter().zip(&b) {
        assert_eq!(a, b, "{when}");
    }
    assert_eq!(a.len(), b.len(), "{when}");
}

/// The proof that a card that has room for everything sees no difference: 400
/// textures of all kinds, with the share and without, through an arrival, a
/// change of the maximum resolution and a photo.
#[test]
fn with_room_for_everything_all_is_as_without_a_share() {
    let place = |share: Option<Share>| {
        let mut draw = Draw(7);
        let mut s = streamer((1..=400).map(|n| draw.texture(n)).collect());
        s.bc7 = true;
        s.share = share;
        // (as the steps leave it on a card that has room)
        s.to_lower = 0;
        s.ui_wanted.extend([id(1), id(2), id(3)]);
        s
    };
    let [mut shared, mut alone] = [Some(Share::default()), None].map(place);
    let start = Instant::now();
    let (mut lowered, mut wanted) = (0, HashSet::new());
    for pass in 0..12 {
        let now = start + Duration::from_secs(pass);
        for s in [&mut shared, &mut alone] {
            match pass {
                2 => s.adaptive.arrive(now),
                6 => s.set_max_resolution(512),
                8 => s.full_resolution = true,
                10 => s.full_resolution = false,
                _ => {}
            }
            s.adaptive.tick(now, true, false);
            let mut draw = Draw(100 + pass);
            (1..=400).for_each(|n| draw.note(s, &id(n)));
            assert!(!read(s, now, 64 << 30), "the card is not short");
        }
        same(&shared, &alone, &format!("before pass {pass}"));
        shared.recompute_wants();
        alone.recompute_wants();
        same(&shared, &alone, &format!("after pass {pass}"));
        lowered += shared.reductions.len();
        wanted.extend(shared.entries.values().map(|e| e.want));
    }
    assert!(lowered > 0 && wanted.len() == 6, "{lowered} lowered, levels {wanted:?}");
    // a pass that comes in between moves nothing
    let before = told(&shared);
    shared.recompute_wants_frozen();
    assert_eq!(told(&shared), before);
}

#[test]
fn a_short_memory_goes_where_it_shows_the_most() {
    let mut s = crowded();
    let now = Instant::now();
    assert!(read(&mut s, now, 100 * MB), "the card is short");
    assert!(!s.roomy() && s.follows() && s.may_hold() && s.boosts());
    let wants: Vec<u8> = (1..=64).map(|n| s.entries[&id(n)].want).collect();
    assert_eq!((wants[0], wants[63]), (5, 0), "{wants:?}");
    // (a quarter of a level is a texture's own)
    assert!((0..59).all(|n| wants[n] >= wants[n + 5]), "{wants:?}");
    // what shows least goes first, and no more than the room that is needed
    let first = s.reductions.back().expect("some to lower").id;
    assert!((1..=5).any(|n| first == id(n)));
    for _ in 0..64 {
        s.reduce(Duration::ZERO, |_, levels, _| ShrinkResult::Applied(levels));
    }
    assert_eq!((s.to_lower, s.entries[&id(64)].decoded), (0, Some(0)));
    assert!((70 * MB..95 * MB).contains(&on_card(&s)), "{} MB", on_card(&s) >> 20);
    // and nothing of it is loaded again
    let rests = |s: &TextureStreamer| s.entries.values().all(|e| e.decoded.is_some_and(|level| level <= e.want));
    assert!(rests(&s));
    read(&mut s, now + Duration::from_secs(1), 100 * MB);
    s.recompute_wants();
    assert!(rests(&s) && s.to_lower == 0);
}

#[test]
fn a_size_noted_between_two_passes_has_the_level_that_the_memory_leaves() {
    let mut s = crowded();
    read(&mut s, Instant::now(), 100 * MB);
    let small = id(3);
    assert_eq!(s.entries[&small].want, 5);
    s.note_scenery_usage(&small, 300.0);
    let e = s.entries.get_mut(&small).unwrap();
    let (want, asked) = (e.want, discard_for(1024.0, 300.0, None));
    assert!(asked < want && want < 5, "{want}");
    // a worker that has its whole file chooses that level too
    assert_eq!(View::of(e).wanted(&file(1024), false), want);
    // of a file of unknown size, the first bytes asked for are fewer
    (e.info, e.decoded) = (None, None);
    let bytes = TextureStreamer::bytes_needed(e);
    e.cut = f32::NEG_INFINITY;
    assert!(bytes < TextureStreamer::bytes_needed(e));
}

/// A particle's texture is asked for ahead while no camera sees it
/// (`note_usage_unseen`): the memory must not take that for its size on
/// screen, or turning round for a second would blur it.
#[test]
fn a_particle_out_of_view_keeps_its_texture_as_long_as_a_face_does() {
    let levels = |note: fn(&mut TextureStreamer, &Uuid)| {
        let mut s = crowded();
        read(&mut s, Instant::now(), 100 * MB);
        s.recompute_wants();
        let largest = id(64);
        let mut levels = vec![s.entries[&largest].want];
        for _ in 0..3 {
            for n in 1..64 {
                s.note_scenery_usage(&id(n), 50.0 * 1.06f32.powi(n as i32));
            }
            note(&mut s, &largest);
            s.recompute_wants();
            levels.push(s.entries[&largest].want);
        }
        levels
    };
    let face = levels(|s, id| s.note_usage_away(id, 2000.0));
    let particle = levels(|s, id| {
        s.note_usage_unseen(id, 128.0);
        s.note_usage_away(id, 2000.0);
    });
    let shown_small = levels(|s, id| s.note_usage(id, 128.0));
    assert_eq!(particle, face);
    assert_eq!(particle[0], 0);
    assert!(particle[3] < shown_small[3], "{particle:?}, {shown_small:?} when it shows small");
}

#[test]
fn nothing_is_lowered_before_its_room_is_needed() {
    let mut s = crowded();
    read(&mut s, Instant::now(), 100 * MB);
    let listed = s.reductions.len();
    s.to_lower = 0;
    s.reduce(Duration::ZERO, |_, _, _| panic!("there is room"));
    assert_eq!(s.reductions.len(), listed);
    // the next one is shown much larger since that pass: another one goes
    let next = s.reductions.back().unwrap().id;
    s.note_scenery_usage(&next, 2000.0);
    s.to_lower = 1;
    s.reduce(Duration::ZERO, |_, levels, _| ShrinkResult::Applied(levels));
    assert_eq!((s.stats.reduced, s.entries[&next].decoded), (1, Some(0)));
}

/// A damaged file, or one made for it, would else have every other texture blurred
/// for as long as something shows it.
#[test]
fn a_header_that_claims_any_size_takes_nothing_from_the_others() {
    let mut s = streamer(vec![texture(1, 1024, Some(0)), texture(2, 1024, None)]);
    for n in [1, 2] {
        s.note_scenery_usage(&id(n), 1024.0);
    }
    for (side, levels) in [(1024, 5), (16_384, 5), (1 << 20, 5), (u32::MAX, 5), (u32::MAX, 0)] {
        s.entries.get_mut(&id(2)).unwrap().info = Some(J2kInfo { levels, ..file(side) });
        read(&mut s, Instant::now(), 64 * MB);
        s.recompute_wants_frozen();
        assert_eq!((s.entries[&id(1)].want, s.to_lower), (0, 0), "{side}, {levels} levels");
    }
}

#[test]
fn a_lower_maximum_waits_for_its_pages_and_for_nothing_else() {
    let mut s = crowded();
    read(&mut s, Instant::now(), 100 * MB);
    s.set_max_resolution(512);
    s.recompute_wants_frozen();
    let over = |s: &TextureStreamer| s.reductions.iter().filter(|r| r.reason == ReductionReason::MaxResolution).count();
    let (first, others) = (over(&s), s.reductions.len() - over(&s));
    assert!(first > 1 && others > 1, "{first} and {others}");
    // no page has room for any of them yet, nor for what the share lowers
    let second = Duration::from_secs(1);
    s.reduce(second, |_, _, _| ShrinkResult::Wait(1));
    assert_eq!((over(&s), s.reductions.len()), (first, first + others));
    // then nothing has to be lowered any more, but the maximum has not moved
    s.to_lower = 0;
    s.reduce(second, |_, _, _| ShrinkResult::Wait(2));
    assert_eq!((over(&s), s.reductions.len()), (first, first + others));
    for _ in 0..first {
        s.reduce(second, |_, levels, _| ShrinkResult::Applied(levels));
    }
    assert_eq!((over(&s), s.reductions.len()), (0, others));
    assert_eq!(s.stats.reduced as usize, first);
}

#[test]
fn a_window_behind_keeps_the_avatars_and_gaming_mode_only_what_it_shows() {
    let mut s = streamer((1..=6).map(|n| texture(n, 1024, Some(0))).collect());
    // the world, another avatar, ours, a HUD, the interface, a shape
    s.entries.get_mut(&id(2)).unwrap().source = bake();
    let own = s.entries.get_mut(&id(3)).unwrap();
    (own.source, own.urgent) = (bake(), true);
    s.ui_wanted.insert(id(5));
    s.entries.get_mut(&id(6)).unwrap().keep_pixels = true;
    for n in [1, 2, 3, 5, 6] {
        s.note_scenery_usage(&id(n), 1024.0);
    }
    s.note_usage_fixed(&id(4), 1024.0);
    s.recompute_wants();
    let wants = |s: &mut TextureStreamer, now| {
        read(s, now, 8 << 30);
        [1, 2, 3, 4, 5, 6].map(|n| s.entries[&id(n)].want)
    };
    let now = Instant::now();
    assert_eq!(wants(&mut s, now), [0; 6]);

    let behind = now + texture_budget::MINIMIZED_AFTER;
    s.background.update(now, false, true, false);
    s.background.update(behind, false, true, false);
    assert_eq!(wants(&mut s, behind), [2, 0, 0, 0, 0, 0], "two levels");
    assert!(s.to_lower > 0 && s.reductions.len() == 1 && !s.wants_dropped());
    s.stepped_back = true;
    assert_eq!(wants(&mut s, behind), [5, 5, 5, 0, 0, 0]);
    assert!(s.reductions.len() == 3 && s.wants_dropped() && !s.may_hold());

    // in front again: all as it was
    s.stepped_back = false;
    s.background.update(behind, true, false, false);
    assert_eq!(wants(&mut s, behind), [0; 6]);
    assert!(s.reductions.is_empty() && s.to_lower == 0 && !s.wants_dropped());
}

#[test]
fn a_page_that_the_driver_refused_makes_room_at_once() {
    let mut s = crowded();
    let now = Instant::now();
    assert!(!read(&mut s, now, 1 << 30));
    assert!(s.roomy() && s.may_hold() && !s.in_crisis() && s.reductions.is_empty());
    let refused = Card {
        refused: 1,
        ..card(&s, 1 << 30)
    };
    // (a minute from now: it still refuses at the next line)
    assert!(s.press_share(now + Duration::from_secs(60), refused));
    assert!(!s.roomy() && !s.may_hold() && s.in_crisis());
    assert!(s.to_lower > 0 && !s.reductions.is_empty());
    // a new device begins again
    let mut slots = Slots::default();
    slots.left.extend(100..200);
    s.gpu_reset_into(&mut slots);
    assert!(!s.in_crisis() && s.roomy());
}

/// A logout on a card that was short, then the same place on a card that has
/// room for it.
#[test]
fn a_session_does_not_begin_with_the_cut_of_the_one_before() {
    let mut s = crowded();
    let now = Instant::now();
    assert!(read(&mut s, now, 64 * MB));
    let held_back = |s: &TextureStreamer| s.entries.values().filter(|e| e.limit().is_some_and(|side| side < 1024)).count();
    assert!(held_back(&s) > 10 && !s.roomy());
    assert!(s.leave_share(), "the card was short");
    assert!(held_back(&s) == 0 && s.roomy(), "before any pass");
    assert!(!read(&mut s, now + Duration::from_millis(250), 1 << 30));
    s.recompute_wants();
    let wanted = |s: &TextureStreamer| (1..=64).map(|n| s.entries[&id(n)].want).collect::<Vec<_>>();
    let mut alone = crowded();
    alone.share = None;
    alone.recompute_wants();
    assert_eq!(wanted(&s), wanted(&alone));
    assert!(!s.leave_share(), "this time it was not");
}

/// A window behind gives its textures back: at the logout, that says something
/// of the card only where it was past the driver's budget.
#[test]
fn a_window_behind_is_not_a_card_that_is_short() {
    let start = Instant::now();
    let short = |crowds: bool, share: bool| {
        let mut s = crowded();
        if !share {
            s.share = None;
            s.pressure.hold_max(start);
        }
        s.step_behind(start, crowds);
        assert!(!s.roomy(), "it gives its textures back");
        s.leave_share()
    };
    for share in [true, false] {
        assert!(!short(false, share), "room for all of them");
        assert!(short(true, share), "past the budget");
    }
    // the textures had no room for all of them before it went behind
    let mut s = crowded();
    assert!(read(&mut s, start, 100 * MB));
    let long = start + texture_budget::BACKGROUNDED_AFTER;
    for now in [start, long] {
        s.background.update(now, false, false, false);
    }
    read(&mut s, long, 100 * MB);
    assert!(s.leave_share());
}

#[test]
fn a_finer_picture_waits_for_its_room_and_a_first_one_does_not() {
    let mut b = RefreshBench::with_pack();
    b.s.share = Some(Share::default());
    // one shows nothing, the other a blurred picture; the disk has them both
    for (n, decoded) in [(1, None), (2, Some(4))] {
        b.keep(id(n), 256, 0, b"file");
        let (_, mut e) = texture(n, 256, decoded);
        (e.cache_state, e.need_px) = (0, 256.0);
        e.sight.tell(256.0);
        TextureStreamer::settle(&mut b.s.todo, &mut b.s.counts, id(n), &mut e);
        b.s.entries.insert(id(n), e);
    }
    b.cache().settle();
    // the card is full with as much as one of them would take
    let whole = TEXELS.chain(TexelFormat::Rgba8, 256, 256);
    let card = |target| Card {
        target,
        pages: whole,
        live: whole,
        usage: 0,
        budget: 0,
        refused: 0,
    };
    let now = Instant::now();
    assert!(b.s.press_share(now, card(whole)));
    assert_eq!([1, 2].map(|n| b.s.entries[&id(n)].want), [1, 1]);
    let decoding = |b: &mut RefreshBench| {
        b.s.update(&b.jobs, &b.fetcher, None);
        [1, 2].map(|n| b.s.entries[&id(n)].decoding)
    };
    assert_eq!(decoding(&mut b), [true, false]);
    // (it is looked at again at each frame, and no page is made for it)
    assert!(b.s.entries[&id(2)].queued);
    assert_eq!((b.s.decodes, b.s.coming.values().sum::<u32>()), (1, 1));
    assert_eq!(decoding(&mut b), [true, false]);
    // there is room at last
    b.s.press_share(now + Duration::from_millis(250), card(64 * MB));
    assert_eq!(decoding(&mut b), [true, true]);
    assert_eq!((b.s.decodes, b.s.coming.values().sum::<u32>()), (2, 2));
}

/// The room that the meshes are told is where the guard goes up once every
/// texture has come: not before they take it, and as soon as they do, on any
/// card.
#[test]
fn the_meshes_are_told_what_they_can_take_before_the_memory_is_guarded() {
    use crate::gpu_load::{left, oversubscribed};
    let mut draw = Draw(11);
    let now = Instant::now();
    let mut causes = [0; 3];
    for _ in 0..6000 {
        // (a card of 1 GB, one time out of four)
        let most = if draw.below(4) == 0 { 300 } else { 9000 };
        let budget = 700 + draw.below(most);
        let pages = 20 + draw.below(budget / 2);
        let rest = draw.below(budget - pages);
        let (setting, steady) = (pages + pages / 10 + draw.below(8000), draw.below(3) > 0);
        // of an integrated GPU, one time out of four
        let shared_budget = if draw.below(4) == 0 { budget / 4 * 3 * MB } else { 0 };
        // other programs on the card, one time out of two
        let total = budget / 8 * 9 * MB;
        let others = (draw.below(2) == 0).then(|| draw.below(budget / 2));
        // (our own count can be ahead of the driver's, or behind)
        let ahead = draw.below(3) * 30;
        let video = |pages: u64, more: u64| aurora_render::vram::VideoMemory {
            budget: budget * MB,
            usage: (pages + rest + more) * MB,
            allocated: (pages + rest + more + ahead).saturating_sub(30) * MB,
            shared_budget,
            passing: 0,
        };
        let held = |usage: u64| others.map(|others| others * MB + usage);
        let guarded = |more| {
            let mut s = streamer(Vec::new());
            s.adaptive.tick(now, true, false);
            let video = video(pages, more);
            let over = held(video.usage).map_or(0, |held| oversubscribed(total, held, video.usage));
            let target = texture_budget::texture_target(setting * MB, pages * MB, Some(video), steady);
            let card = Card {
                target: texture_budget::relieve(target, texture_budget::Relief::default().update(1, pages * MB, over)),
                pages: pages * MB,
                live: pages * MB,
                usage: video.usage.max(video.allocated),
                budget: budget * MB,
                refused: 0,
            };
            let short = s.press_share(now, card);
            (s.guarding_memory(), usize::from(short) + usize::from(short && over > 0))
        };
        if guarded(0).0 {
            continue;
        }
        // (a part of the textures may still be on its way)
        let there = if draw.below(2) == 0 { pages } else { draw.below(pages) };
        let card = video(there, 0);
        let left = held(card.usage).map(|held| left(total, held));
        let room = texture_budget::room_for_meshes(there * MB, pages * MB, Some(card), steady, left).expect("the driver tells") / MB;
        assert!(
            !guarded(room.saturating_sub(1)).0,
            "{budget} {pages} {there} {rest} {others:?} {room}"
        );
        let (guards, cause) = guarded(room + 2);
        assert!(guards, "{budget} {pages} {there} {rest} {others:?} {room}");
        causes[cause] += 1;
    }
    assert!(causes.iter().all(|&n| n > 200), "{causes:?}");
}

/// Less is wanted of it since a worker took it.
#[test]
fn a_picture_on_its_way_counts_for_the_level_that_is_made() {
    let mut s = streamer(vec![texture(1, 1024, None)]);
    let e = s.entries.get_mut(&id(1)).unwrap();
    (e.decoding, e.making, e.want) = (true, 0, 2);
    assert_eq!(s.share_out(false, Instant::now())[0].coming, Some(0));
}

/// What is out of view casts its shadow, and shows in the water.
#[test]
fn a_card_short_of_memory_still_makes_the_last_level_of_what_nothing_shows() {
    let (now, mut s) = (Instant::now(), crowded());
    assert!(read(&mut s, now, 100 * MB) && !s.roomy() && !s.in_crisis());
    // one more comes: whether it still waits after a frame
    let waits = |s: &mut TextureStreamer, n: u128, jobs: &Jobs| {
        let (_, mut e) = texture(n, 1024, None);
        (e.cache_state, e.want, e.waits) = (3, MAX_DISCARD_LEVEL, true);
        s.entries.insert(id(n), e);
        s.unseen.push_back(id(n));
        s.let_some_out(jobs);
        s.entries[&id(n)].waits
    };
    let (jobs, _results) = Jobs::with_parallelism(4);
    // nothing is drawn, then no worker is free
    s.wants_dropped = true;
    assert!(waits(&mut s, 65, &jobs));
    s.wants_dropped = false;
    let (only, _results) = Jobs::single_worker();
    let (go_on, held) = crossbeam_channel::bounded::<()>(0);
    only.run(move || {
        let _ = held.recv();
    });
    assert!(waits(&mut s, 66, &only));
    drop(go_on);
    // then all of them go, at their last level
    assert!(!waits(&mut s, 67, &jobs));
    let goes = |n| s.todo.contains(&id(n)) && s.entries[&id(n)].want == MAX_DISCARD_LEVEL;
    assert!((65..68).all(goes));
    // the driver refuses a page (a minute from now: it still does at the next line)
    let refused = Card {
        refused: 1,
        ..card(&s, 100 * MB)
    };
    s.press_share(now + Duration::from_secs(60), refused);
    assert!(s.in_crisis() && waits(&mut s, 68, &jobs));
    // the same with the steps
    (s.share, s.foreground.stage) = (None, Recovery::Reclaim);
    assert!(waits(&mut s, 69, &jobs));
    s.foreground.stage = Recovery::Guard;
    assert!(!s.roomy() && !waits(&mut s, 70, &jobs));
}
