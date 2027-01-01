//! The pass over very many textures that takes some of them in each frame
//! (`TextureStreamer::recompute_wants_in_turns`).

use super::fit::Card;
use super::tests::entry;
use super::*;

const MANY: u128 = 9_500;

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n + 1)
}

/// The nth covers so many pixels.
fn size(n: u128) -> f32 {
    [30.0, 90.0, 200.0, 500.0, 900.0][n as usize % 5]
}

fn place(textures: u128, short: bool) -> TextureStreamer {
    let mut s = TextureStreamer::new(PathBuf::new());
    for n in 0..textures {
        let decoded = [Some(0), Some(2), None][n as usize % 3];
        s.entries.insert(id(n), entry(decoded, 0.0));
    }
    if short {
        s.crowd(Instant::now());
    }
    sees(&mut s, textures);
    s
}

/// What the 30 frames before a pass note.
fn sees(s: &mut TextureStreamer, textures: u128) {
    for n in 0..textures {
        match n % 7 {
            0 => s.note_usage_away(&id(n), size(n)),
            1 => s.note_remote_usage(&id(n), size(n)),
            _ => s.note_usage(&id(n), size(n)),
        }
    }
}

/// A whole pass; how many frames it took.
fn in_turns(s: &mut TextureStreamer) -> usize {
    s.recompute_wants_in_turns(true);
    let mut frames = 1;
    while s.turns.is_some() {
        s.recompute_wants_in_turns(false);
        frames += 1;
    }
    frames
}

fn found(s: &TextureStreamer) -> Vec<(Uuid, u8, [f32; 4], f32)> {
    let mut found: Vec<_> = s
        .entries
        .iter()
        .map(|(id, e)| (*id, e.want, [e.need_px, e.away_px, e.fixed_px, e.seen_px], e.cut))
        .collect();
    found.sort_unstable_by_key(|(id, ..)| *id);
    found
}

#[test]
fn a_pass_in_turns_finds_what_a_pass_at_once_does() {
    for short in [false, true] {
        let (mut once, mut turns) = (place(MANY, short), place(MANY, short));
        for pass in 1..=3 {
            once.recompute_wants();
            let frames = in_turns(&mut turns);
            assert!((4..15).contains(&frames), "{frames} frames");
            assert!(found(&once) == found(&turns), "pass {pass}, short of memory: {short}");
            let listed = |s: &TextureStreamer| s.reductions.iter().map(|r| (r.id, r.keep, r.held)).collect::<Vec<_>>();
            assert_eq!(listed(&once), listed(&turns));
            assert_eq!(short, !turns.reductions.is_empty());
            assert_eq!(once.pending_in_view(), turns.pending_in_view());
            assert_eq!(once.wants_passes(), turns.wants_passes());
            sees(&mut once, MANY);
            sees(&mut turns, MANY);
        }
    }
}

#[test]
fn few_textures_have_their_pass_in_one_frame() {
    let mut s = place(fit::IN_TURN as u128, true);
    assert_eq!(in_turns(&mut s), 1);
    let mut s = place(fit::IN_TURN as u128 + 1, true);
    assert_eq!(in_turns(&mut s), 4);
}

#[test]
fn no_frame_of_a_pass_in_turns_has_every_texture() {
    let mut s = place(MANY, false);
    let halved = |s: &TextureStreamer| (0..MANY).filter(|n| n % 7 > 0 && s.entries[&id(*n)].need_px < size(*n)).count();
    s.recompute_wants_in_turns(true);
    let mut before = halved(&s);
    assert_eq!(before, 0);
    while s.turns.is_some() {
        s.recompute_wants_in_turns(false);
        let now = halved(&s);
        assert!(now - before <= fit::IN_TURN, "{} in one frame", now - before);
        before = now;
    }
    assert_eq!(before, (0..MANY).filter(|n| n % 7 > 0).count());
}

/// No size from the pass before makes the cut come out higher: what the camera
/// leaves behind takes no level from the others.
#[test]
fn textures_that_get_smaller_during_a_pass_in_turns_follow_as_at_once() {
    let further = |s: &mut TextureStreamer| (0..MANY).for_each(|n| s.note_usage(&id(n), size(n) / 8.0));
    for short in [false, true] {
        for frames in 0..6 {
            let (mut once, mut turns) = (place(MANY, short), place(MANY, short));
            once.recompute_wants();
            in_turns(&mut turns);
            let cuts: Vec<f32> = found(&turns).iter().map(|(.., cut)| *cut).collect();
            // (the smaller sizes come before the pass, or in one of its frames)
            further(&mut once);
            once.recompute_wants();
            if frames == 0 {
                further(&mut turns);
            }
            turns.recompute_wants_in_turns(true);
            for frame in 1.. {
                if frame == frames {
                    further(&mut turns);
                }
                if turns.turns.is_none() {
                    break;
                }
                turns.recompute_wants_in_turns(false);
            }
            assert!(found(&turns).iter().zip(&cuts).all(|((.., cut), before)| cut <= before));
            // and with the next passes nothing is left of the difference
            for _ in 0..4 {
                further(&mut once);
                further(&mut turns);
                once.recompute_wants();
                in_turns(&mut turns);
            }
            assert!(found(&once) == found(&turns), "in frame {frames}, short of memory: {short}");
        }
    }
}

/// Nothing tells of them any more: the look of the first half would still have
/// the size of the pass before.
#[test]
fn textures_that_leave_the_view_get_coarser_in_turns_as_at_once() {
    let (mut once, mut turns) = (place(MANY, false), place(MANY, false));
    let wanted = |s: &TextureStreamer| found(s).iter().map(|(_, want, ..)| u64::from(*want)).sum::<u64>();
    once.recompute_wants();
    let before = wanted(&once);
    in_turns(&mut turns);
    for pass in 1..=4 {
        once.recompute_wants();
        in_turns(&mut turns);
        assert!(found(&once) == found(&turns), "pass {pass}");
    }
    assert!(wanted(&once) > before);
}

/// Where the camera goes, a size is noted in any frame of a pass.
#[test]
fn a_size_noted_during_a_pass_in_turns_counts_in_full() {
    for frames in 1..6 {
        let mut s = place(MANY, false);
        in_turns(&mut s);
        sees(&mut s, MANY);
        s.recompute_wants_in_turns(true);
        for _ in 1..frames {
            s.recompute_wants_in_turns(false);
        }
        // (small so far, and now in front of the camera)
        let grown: Vec<u128> = (0..MANY).filter(|n| n % 5 == 0 && n % 7 > 1).collect();
        for n in &grown {
            s.note_usage(&id(*n), 900.0);
        }
        while s.turns.is_some() {
            s.recompute_wants_in_turns(false);
        }
        for n in &grown {
            let e = &s.entries[&id(*n)];
            assert_eq!(e.px_now(), 900.0, "noted in frame {frames}");
            assert_eq!(e.want, discard_for(1024.0, 900.0, None), "noted in frame {frames}");
        }
    }
}

#[test]
fn a_budget_that_changes_leaves_a_pass_in_turns_under_way_and_no_size_is_halved_twice() {
    for frames in 1..6 {
        let mut s = place(MANY, false);
        s.recompute_wants_in_turns(true);
        for _ in 1..frames {
            s.recompute_wants_in_turns(false);
        }
        assert!(s.turns.is_some());
        // (over its room, the card has them looked at once a second at most)
        s.crowd(Instant::now() + Duration::from_secs(2));
        assert!(!s.reductions.is_empty(), "the room is asked for at once");
        assert!(s.turns.is_some());
        while s.turns.is_some() {
            s.recompute_wants_in_turns(false);
        }
        for n in (0..MANY).filter(|n| n % 7 > 0) {
            assert_eq!(s.entries[&id(n)].need_px, size(n) / 2.0);
            assert_eq!(s.entries[&id(n)].px_now(), size(n));
        }
    }
}

#[test]
fn a_photo_has_every_texture_in_one_frame() {
    let mut s = place(MANY, false);
    s.recompute_wants_in_turns(true);
    s.full_resolution = true;
    s.recompute_wants_in_turns(false);
    assert!(s.turns.is_none());
    assert_eq!(s.wants_passes(), 1);
    assert!((0..MANY).filter(|n| n % 7 > 0).all(|n| s.entries[&id(n)].want == 0));
}

#[test]
fn textures_may_come_and_go_during_a_pass_in_turns() {
    let mut s = place(MANY, true);
    s.recompute_wants_in_turns(true);
    for n in 0..MANY / 2 {
        s.entries.remove(&id(n));
    }
    for n in MANY..2 * MANY {
        s.entries.insert(id(n), entry(None, 0.0));
        s.note_usage(&id(n), 900.0);
    }
    while s.turns.is_some() {
        s.recompute_wants_in_turns(false);
    }
    // (the new ones have theirs at the next pass)
    assert_eq!(s.entries[&id(MANY)].need_px, 900.0);
    in_turns(&mut s);
    assert_eq!(s.entries[&id(MANY)].need_px, 450.0);
    assert_eq!(s.wants_passes(), 3);
}

/// The drawing pauses in the middle of a pass, and most textures are gone when
/// it goes on: the pass that few textures have at once is the only one then.
#[test]
fn a_pass_in_turns_that_was_broken_off_halves_nothing_after_one_at_once() {
    for frames in 1..6 {
        let mut s = place(MANY, false);
        s.recompute_wants_in_turns(true);
        for _ in 1..frames {
            s.recompute_wants_in_turns(false);
        }
        assert!(s.turns.is_some());
        for n in 1000..MANY {
            s.entries.remove(&id(n));
        }
        s.recompute_wants_in_turns(true);
        let after = found(&s);
        for _ in 0..20 {
            s.recompute_wants_in_turns(false);
        }
        assert!(found(&s) == after, "broken off in frame {frames}");
    }
}

/// While much arrives, a texture that the camera is put on has no limit any
/// more: also where that comes between its look and its turn to have its level.
#[test]
fn a_texture_in_focus_keeps_its_finer_level_through_a_pass_in_turns() {
    let now = Instant::now();
    let mut s = place(MANY, false);
    s.adaptive.arrive(now);
    s.adaptive.tick(now, true, false);
    in_turns(&mut s);
    sees(&mut s, MANY);
    s.recompute_wants_in_turns(true);
    while !s.turns.as_ref().unwrap().looked() {
        s.recompute_wants_in_turns(false);
    }
    // (the card has a level of 256 pixels of each, the limit)
    let picked: Vec<Uuid> = (0..MANY).filter(|n| size(*n) == 900.0 && n % 3 == 1 && n % 7 > 1).map(id).collect();
    let limited: Vec<u8> = picked.iter().map(|id| s.entries[id].want).collect();
    s.adaptive.focus.extend(picked.iter().copied());
    s.refine_focus();
    let finer: Vec<u8> = picked.iter().map(|id| s.entries[id].want).collect();
    assert!(finer.iter().zip(&limited).all(|(finer, limited)| finer < limited));
    while s.turns.is_some() {
        s.recompute_wants_in_turns(false);
    }
    let after: Vec<u8> = picked.iter().map(|id| s.entries[id].want).collect();
    assert_eq!(after, finer);
}

/// A teleport that ends lets go of the finer levels it asked for: also where
/// that comes between the look at a texture and its turn to have its level.
#[test]
fn a_level_that_a_teleport_lets_go_of_does_not_come_back_in_a_pass_in_turns() {
    for frames in 1..6 {
        let mut s = place(MANY, false);
        // (small on screen, and its level 2 on the card)
        let ahead: Vec<Uuid> = (0..MANY).filter(|n| n % 5 == 0 && n % 3 == 1).map(id).collect();
        for id in &ahead {
            s.entries.get_mut(id).unwrap().hold = Some(travel::Hold::default());
        }
        in_turns(&mut s);
        assert!(ahead.iter().all(|id| s.entries[id].want == 0));
        s.recompute_wants_in_turns(true);
        for _ in 1..frames {
            s.recompute_wants_in_turns(false);
        }
        for id in &ahead {
            let e = s.entries.get_mut(id).unwrap();
            assert!(e.hold_at(2));
            e.want = 2;
        }
        while s.turns.is_some() {
            s.recompute_wants_in_turns(false);
        }
        assert!(ahead.iter().all(|id| s.entries[id].want == 2), "let go of in frame {frames}");
    }
}

/// The frames of a place on a clock of its own: in each the pass, or its part
/// of it, then the memory as it is read a few times a second, short all along.
struct Frames {
    start: Instant,
    fps: f64,
    frame: u32,
    read: Option<Instant>,
    at_once: bool,
    /// How many times the memory had every texture looked at during a pass in
    /// turns.
    during: usize,
}

impl Frames {
    fn of(fps: f64, at_once: bool) -> Self {
        Self {
            start: Instant::now(),
            fps,
            frame: 0,
            read: None,
            at_once,
            during: 0,
        }
    }

    fn next(&mut self, s: &mut TextureStreamer) {
        let now = self.start + Duration::from_secs_f64(f64::from(self.frame) / self.fps);
        let begins = self.frame.is_multiple_of(30);
        if !self.at_once {
            s.recompute_wants_in_turns_at(begins, now);
        } else if begins {
            s.recompute_wants_with(true, now);
        }
        if self.read.is_none_or(|at| now.duration_since(at) >= BUDGET_EVERY) {
            self.read = Some(now);
            let (passes, under_way) = (s.wants_passes(), s.turns.is_some());
            s.crowd(now);
            if s.wants_passes() > passes {
                self.during += usize::from(under_way);
            }
        }
        self.frame += 1;
    }
}

/// On a card short of memory that has every texture looked at again and again
/// between two passes: whatever the frame where that comes, each size that
/// nothing tells of any more is halved once in 30 frames.
#[test]
fn each_size_is_halved_once_in_a_pass_where_the_memory_stays_short() {
    const PASSES: i32 = 8;
    // (rates at which the memory asks in the middle of a pass, and one where it
    // never does)
    for (textures, fps, during) in [
        (12_000, 30.0, false),
        (12_000, 25.0, true),
        (48_000, 28.0, true),
        (48_000, 10.0, true),
    ] {
        let mut s = place(textures, true);
        for n in 0..textures {
            s.note_usage_waited(&id(n), size(n), size(n), false);
            s.note_usage_away(&id(n), size(n));
        }
        let mut frames = Frames::of(fps, false);
        for _ in 0..30 * PASSES {
            frames.next(&mut s);
        }
        assert_eq!(frames.during > 0, during, "{textures} textures, {fps} fps");
        let once_a_pass = |n: u128, px: f32| px == size(n) / 2f32.powi(PASSES);
        for n in 0..textures {
            let e = &s.entries[&id(n)];
            let halved = [e.need_px, e.away_px, e.waited_px].iter().all(|px| once_a_pass(n, *px));
            assert!(halved && !e.sight.again(), "{textures} textures, {fps} fps: {n}");
        }
    }
}

/// The objects tell their sizes in turn, a thirtieth of them in each frame. At
/// rest nothing changes, in no frame, however the memory asks.
#[test]
fn a_still_place_short_of_memory_keeps_its_levels_in_every_frame() {
    for (textures, fps) in [(12_000, 60.0), (12_000, 25.0), (12_000, 10.0)] {
        let (mut once, mut turns) = (place(textures, true), place(textures, true));
        let (mut at_once, mut in_turns) = (Frames::of(fps, true), Frames::of(fps, false));
        // (a file that is not there yet has its level from each size told, too)
        (once.follow_growth, turns.follow_growth) = (false, false);
        let mut wants = Vec::new();
        // (the cut comes down once it could for four seconds)
        let settled = 30 * (fps as u32 / 5 + 2);
        for frame in 0..settled + 30 * 8 {
            for s in [&mut once, &mut turns] {
                // (each on two faces, the larger one in another frame)
                for n in (0..textures).filter(|n| (n % 30) as u32 == frame % 30) {
                    s.note_usage(&id(n), size(n));
                }
                for n in (0..textures).filter(|n| ((n / 30 + n) % 30) as u32 == frame % 30) {
                    s.note_usage(&id(n), size(n) / 3.0);
                }
            }
            at_once.next(&mut once);
            in_turns.next(&mut turns);
            let now = |s: &TextureStreamer| found(s).iter().map(|(_, want, _, cut)| (*want, *cut)).collect::<Vec<_>>();
            if frame == settled {
                wants = now(&once);
                assert!(wants.iter().any(|(_, cut)| *cut > f32::NEG_INFINITY));
            }
            if frame >= settled {
                assert!(now(&once) == wants, "at once, {fps} fps, frame {frame}");
                assert!(now(&turns) == wants, "in turns, {fps} fps, frame {frame}");
            }
        }
    }
}

/// Its file of unknown size passes for one of 512 pixels.
#[test]
fn a_header_that_arrives_during_a_pass_in_turns_counts_in_its_level() {
    let (mut once, mut turns) = (place(MANY, false), place(MANY, false));
    let read = |s: &mut TextureStreamer| {
        let unknown = s.entries.values_mut().filter(|e| e.decoded.is_none());
        unknown.for_each(|e| e.info = Some(super::tests::file(2048)));
    };
    in_turns(&mut turns);
    sees(&mut turns, MANY);
    turns.recompute_wants_in_turns(true);
    while !turns.turns.as_ref().unwrap().looked() {
        turns.recompute_wants_in_turns(false);
    }
    read(&mut turns);
    while turns.turns.is_some() {
        turns.recompute_wants_in_turns(false);
    }
    once.recompute_wants();
    sees(&mut once, MANY);
    read(&mut once);
    once.recompute_wants();
    let other = found(&once).iter().zip(&found(&turns)).filter(|(a, b)| a.1 != b.1).count();
    assert_eq!(other, 0, "of {MANY} have another level");
}

/// One that is out of view for some time counts with what it would cover: in
/// full, also where something of it changed since its look.
#[test]
fn a_texture_out_of_view_counts_in_full_where_it_is_looked_at_twice() {
    let now = Instant::now();
    let (mut once, mut turns) = (place(MANY, true), place(MANY, true));
    once.recompute_wants_with(true, now);
    turns.recompute_wants_with(true, now);
    let later = now + Duration::from_secs(20);
    let away = |s: &mut TextureStreamer| (0..MANY).for_each(|n| s.note_usage_away(&id(n), 4.0 * size(n)));
    let another = |s: &mut TextureStreamer| s.entries.values_mut().for_each(|e| e.refs += 1);
    away(&mut once);
    another(&mut once);
    once.recompute_wants_with(true, later);
    away(&mut turns);
    turns.recompute_wants_in_turns_at(true, later);
    while !turns.turns.as_ref().unwrap().looked() {
        turns.recompute_wants_in_turns_at(false, later);
    }
    another(&mut turns);
    while turns.turns.is_some() {
        turns.recompute_wants_in_turns_at(false, later);
    }
    assert!(found(&once).iter().any(|(.., cut)| *cut > f32::NEG_INFINITY));
    let levels = |s: &TextureStreamer| s.reductions.iter().map(|r| (r.id, r.keep)).collect::<Vec<_>>();
    assert_eq!(levels(&once), levels(&turns));
    assert!(found(&once) == found(&turns));
}

fn empty_card(room: u64) -> Card {
    Card {
        target: room,
        pages: 0,
        live: 0,
        usage: 0,
        budget: 0,
        refused: 0,
    }
}

/// Textures of which the card has a coarse level.
fn coarse(textures: u128) -> TextureStreamer {
    let mut s = TextureStreamer::new(PathBuf::new());
    for n in 0..textures {
        let mut e = entry(Some(4), 0.0);
        e.gpu_format = TexelFormat::Bc7;
        s.entries.insert(id(n), e);
    }
    s
}

/// Half of them get smaller and the others larger, as where the camera goes
/// from one place to the next: the card has room for all of them before and
/// after, and would have none for each at the larger of its two sizes.
#[test]
fn the_cut_of_a_pass_in_turns_comes_from_the_sizes_of_now() {
    let now = Instant::now();
    let (mut once, mut turns) = (coarse(MANY), coarse(MANY));
    once.press_share(now, empty_card(3 << 30));
    turns.press_share(now, empty_card(3 << 30));
    let covers = |s: &mut TextureStreamer, half: u128| {
        for n in 0..MANY {
            s.note_usage(&id(n), if n % 2 == half { 512.0 } else { 256.0 });
        }
    };
    for (pass, half) in [0, 0, 1, 1].into_iter().enumerate() {
        let now = now + Duration::from_secs(pass as u64);
        covers(&mut once, half);
        covers(&mut turns, half);
        once.recompute_wants_with(true, now);
        turns.recompute_wants_in_turns_at(true, now);
        while turns.turns.is_some() {
            turns.recompute_wants_in_turns_at(false, now);
        }
        let cut = |s: &TextureStreamer| s.share.as_ref().unwrap().cut();
        assert_eq!(cut(&once), cut(&turns), "pass {pass}");
        assert!(found(&once) == found(&turns), "pass {pass}");
    }
}

/// The objects that tell their size between a texture's look and its turn to
/// have its level (more than a third of them, of 48,000) are not counted at half
/// of it. That shows where hardly anything has to be given up.
#[test]
fn the_cut_of_a_still_place_is_the_same_in_turns() {
    for textures in [12_000, 48_000] {
        let start = Instant::now();
        let (mut once, mut turns) = (coarse(textures), coarse(textures));
        let mut cuts = Vec::new();
        for frame in 0..30 * 12 {
            let now = start + Duration::from_secs_f64(f64::from(frame) / 30.0);
            for s in [&mut once, &mut turns] {
                for n in (0..textures).filter(|n| (n % 30) as u32 == frame % 30) {
                    s.note_usage(&id(n), if n / 30 % 2 == 0 { 512.0 } else { 256.0 });
                }
            }
            if frame % 30 == 0 {
                once.recompute_wants_with(true, now);
            }
            turns.recompute_wants_in_turns_at(frame % 30 == 0, now);
            if frame == 89 {
                // (room for all of them but a twentieth)
                let room = once.share.as_ref().unwrap().wants();
                once.press_share(now, empty_card(room));
                turns.press_share(now, empty_card(room));
            }
            if frame > 90 && frame % 30 == 29 {
                let cut = |s: &TextureStreamer| s.share.as_ref().unwrap().cut();
                cuts.push((cut(&once), cut(&turns)));
            }
        }
        assert!(
            cuts.iter().all(|(once, turns)| *once > f32::NEG_INFINITY && once == turns),
            "{cuts:?}"
        );
    }
}

/// The memory gets short once some of the textures have their level: what is to
/// be lowered is found among all of them, not only those whose turn is to come.
#[test]
fn what_is_lowered_is_found_among_all_where_the_memory_gets_short_during_a_pass() {
    let now = Instant::now();
    for frames in 1..6 {
        let (mut once, mut turns) = (place(MANY, false), place(MANY, false));
        once.recompute_wants_with(true, now);
        once.crowd(now + Duration::from_secs(2));
        turns.recompute_wants_in_turns_at(true, now);
        for _ in 1..frames {
            turns.recompute_wants_in_turns_at(false, now);
        }
        turns.crowd(now + Duration::from_secs(2));
        while turns.turns.is_some() {
            turns.recompute_wants_in_turns_at(false, now + Duration::from_secs(2));
        }
        let mut listed = [&once, &turns].map(|s| s.reductions.iter().map(|r| (r.id, r.keep)).collect::<Vec<_>>());
        listed.iter_mut().for_each(|listed| listed.sort_unstable());
        assert_eq!(listed[0].len(), listed[1].len(), "in frame {frames}");
        assert!(!listed[0].is_empty() && listed[0] == listed[1], "in frame {frames}");
    }
}
