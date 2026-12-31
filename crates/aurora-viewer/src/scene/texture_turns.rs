//! The pass over very many textures that takes some of them in each frame
//! (`TextureStreamer::recompute_wants_in_turns`).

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

/// The cut is found with the old size once more, and never comes out higher for
/// it: what the camera leaves behind takes no level from the others.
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
fn a_budget_that_changes_ends_a_pass_in_turns_and_no_size_is_halved_twice() {
    for frames in 1..6 {
        let mut s = place(MANY, false);
        s.recompute_wants_in_turns(true);
        for _ in 1..frames {
            s.recompute_wants_in_turns(false);
        }
        assert!(s.turns.is_some());
        // (over its room, the card has them looked at once a second at most)
        s.crowd(Instant::now() + Duration::from_secs(2));
        assert!(s.turns.is_none());
        assert!(!s.reductions.is_empty(), "the room is asked for at once");
        s.recompute_wants_in_turns(false);
        for n in (0..MANY).filter(|n| n % 7 > 0) {
            assert!(s.entries[&id(n)].need_px >= size(n) / 2.0);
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
