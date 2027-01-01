use super::*;
use crate::camera::track::{MAX_KEYS, Pose, Track, TrackFile};
use crate::director::{Aim, History, KeyAim, Mode, Target, shots};
use crate::director_library::{Imported, Refused, read_import};
use crate::director_montage::{MontagePlayer, Step};
use crate::snapshot::gobos::Gobo;
use crate::snapshot::placed_lights::{Kind, PlacedLights, Stays, is_placed};
use glam::Quat;

const ORIGIN: (u32, u32) = (256_000, 256_000);
/// The world, our avatar in the middle of its region.
pub(super) const STAGE: Stage = Stage {
    origin: ORIGIN,
    avatar: (Vec3::new(128.0, 128.0, 24.0), Quat::IDENTITY),
    podium: None,
    near: Vec3::new(124.0, 128.0, 25.0),
    range: 128.0,
};
pub(super) const RED: Tint = Tint::Rgb([255, 0, 0]);
pub(super) const BLUE: Tint = Tint::Rgb([0, 0, 255]);

/// A white light of brightness 1, two metres from its subject.
pub(super) fn light(slot: u8) -> PlacedLight {
    PlacedLight {
        slot,
        id: Uuid::from_u128(100 + u128::from(slot)),
        brightness: 1.0,
        tint: Tint::Rgb([255; 3]),
        position: [256_126.0, 256_128.0, 25.0],
        target: [256_128.0, 256_128.0, 25.0],
        ..Default::default()
    }
}

pub(super) fn strength(light: u8, on: bool, brightness: f32) -> LightSet {
    LightSet {
        light,
        strength: Some(Strength { on, brightness }),
        tint: None,
        under_way: false,
    }
}

pub(super) fn tint(light: u8, tint: Tint) -> LightSet {
    LightSet {
        light,
        strength: None,
        tint: Some(tint),
        under_way: false,
    }
}

pub(super) fn change(time: f64, fade: f32, sets: &[LightSet]) -> LightChange {
    LightChange {
        time,
        fade,
        sets: sets.to_vec(),
    }
}

/// `lights` at the Start, then `changes`.
pub(super) fn track(lights: &[PlacedLight], changes: &[LightChange]) -> TrackLights {
    TrackLights {
        lights: lights.to_vec(),
        changes: std::iter::once(change(0.0, 0.0, &[])).chain(changes.iter().cloned()).collect(),
    }
}

/// The first light's level and colour at `time`.
fn seen(lights: &TrackLights, moment: Moment) -> (f32, Vec3) {
    let lit = lights.at(moment)[0];
    (Strength::of(&lit.light).level(lit.light.kind), lit.color)
}

fn level(lights: &TrackLights, time: f64) -> f32 {
    seen(lights, Moment::At(time)).0
}

#[track_caller]
fn close(a: f32, b: f32) {
    assert!((a - b).abs() < 1e-3, "{a} is not {b}");
}

#[track_caller]
fn same(a: Vec3, b: Vec3) {
    assert!(a.distance(b) < 1e-3, "{a} is not {b}");
}

#[test]
fn a_fade_starts_and_ends_gently_and_looks_even() {
    let dark = track(&[light(0)], &[change(3.0, 2.0, &[strength(0, false, 1.0)])]);
    for (time, expected) in [(0.0, 1.0), (3.0, 1.0), (4.0, 0.2176), (5.0, 0.0), (99.0, 0.0)] {
        close(level(&dark, time), expected);
    }
    // little near either end
    assert!(1.0 - level(&dark, 3.1) < 0.02 && level(&dark, 4.9) < 0.001);
    let off = PlacedLight { on: false, ..light(0) };
    let comes_on = track(&[off], &[change(3.0, 2.0, &[strength(0, true, 1.0)])]);
    close(level(&comes_on, 4.0), 0.2176);
    close(level(&comes_on, 5.0), 1.0);
}

#[test]
fn a_colour_passes_through_the_mix() {
    let start = PlacedLight { tint: RED, ..light(0) };
    let turns = track(&[start], &[change(1.0, 2.0, &[tint(0, BLUE)])]);
    same(seen(&turns, Moment::At(1.0)).1, Vec3::X);
    same(seen(&turns, Moment::At(2.0)).1, Vec3::new(0.5, 0.0, 0.5));
    same(seen(&turns, Moment::At(3.0)).1, Vec3::Z);
    // the light itself has the nearest colour a screen can show
    assert_eq!(turns.at(Moment::At(2.0))[0].light.tint, Tint::Rgb([188, 0, 188]));
}

/// Outside a fade, a light has the very values that were set: a
/// temperature stays one, and what is off keeps its brightness.
#[test]
fn a_fade_that_is_over_gives_what_was_set() {
    let warm = Tint::Kelvin(3200.0);
    let lights = track(
        &[light(0)],
        &[change(1.0, 1.0, &[tint(0, warm)]), change(4.0, 1.0, &[strength(0, false, 0.7)])],
    );
    let lit = lights.at(Moment::At(3.0))[0].light;
    assert_eq!((lit.tint, lit.on, lit.brightness), (warm, true, 1.0));
    let lit = lights.at(Moment::At(6.0))[0].light;
    assert_eq!((lit.tint, lit.on, lit.brightness), (warm, false, 0.7));
}

#[test]
fn a_second_change_starts_from_where_the_light_is() {
    let lights = track(
        &[light(0)],
        &[
            change(2.0, 4.0, &[strength(0, false, 1.0)]),
            change(4.0, 1.0, &[strength(0, true, 1.0)]),
        ],
    );
    close(level(&lights, 4.0 - 1e-6), 0.2176);
    close(level(&lights, 4.0), 0.2176);
    close(level(&lights, 5.0), 1.0);
}

/// From a light to one that darkens and out again, by nothing at all half way:
/// its colour goes with the light it gives, and what it takes has none.
#[test]
fn a_fade_goes_through_zero_to_a_light_that_darkens() {
    let orange = PlacedLight {
        tint: Tint::Rgb([255, 128, 0]),
        brightness: 0.5,
        ..light(0)
    };
    let changes = [
        change(1.0, 2.0, &[strength(0, true, -0.5)]),
        change(5.0, 2.0, &[strength(0, false, -0.5)]),
    ];
    let lights = track(&[orange], &changes);
    for (time, expected) in [(1.0, 0.5), (2.0, 0.0), (3.0, -0.5), (7.0, 0.0)] {
        close(level(&lights, time), expected);
    }
    // as even to the eye on one side as on the other
    close(level(&lights, 1.5), -level(&lights, 2.5));
    assert!(level(&lights, 1.5) > 0.01 && level(&lights, 6.0) < -0.05);
    let color = |time: f64| Some(lights.frame_lights(Moment::At(time), &STAGE, 7, &|_| None).first()?.light.color);
    for step in 0..=40 {
        let time = 1.0 + f64::from(step) * 0.05;
        let Some(color) = color(time) else {
            assert!((time - 2.0).abs() < 0.25, "it shines at {time}");
            continue;
        };
        assert!(color.is_finite(), "{time}: {color}");
        if time < 2.0 {
            assert!(color.x > color.y && color.y > color.z && color.z >= 0.0, "{time}: {color}");
        } else {
            assert!(color.x < 0.0 && color.x == color.y && color.y == color.z, "{time}: {color}");
        }
    }
    same(color(3.0).expect("on"), Vec3::splat(-0.5 * 3.25));
    let last = lights.at(Moment::At(8.0))[0].light;
    assert_eq!((last.on, last.brightness), (false, -0.5));
    assert!(color(8.0).is_none());
}

#[test]
fn the_two_sides_fade_apart() {
    let start = PlacedLight { tint: RED, ..light(0) };
    let turns = change(1.0, 30.0, &[tint(0, BLUE)]);
    let alone = track(&[start], std::slice::from_ref(&turns));
    let dimmed = track(&[start], &[turns, change(10.0, 1.0, &[strength(0, true, 0.4)])]);
    for time in [5.0, 10.5, 20.0, 31.0] {
        assert_eq!(seen(&dimmed, Moment::At(time)).1, seen(&alone, Moment::At(time)).1, "{time}");
    }
    close(level(&dimmed, 20.0), 0.4);
    close(level(&alone, 20.0), 1.0);
}

#[test]
fn a_dark_light_comes_on_in_its_new_colour() {
    for dark in [
        PlacedLight { on: false, ..light(0) },
        PlacedLight {
            brightness: 0.0,
            ..light(0)
        },
    ] {
        let sets = [LightSet {
            tint: Some(BLUE),
            ..strength(0, true, 1.0)
        }];
        let lights = track(&[dark], &[change(3.0, 2.0, &sets)]);
        let (level, color) = seen(&lights, Moment::At(4.0));
        close(level, 0.2176);
        assert_eq!(color, Vec3::Z);
    }
}

#[test]
fn a_fade_of_nothing_switches_at_once() {
    let both = LightSet {
        tint: Some(BLUE),
        ..strength(0, false, 1.0)
    };
    let lights = track(&[light(0)], &[change(3.0, 0.0, &[both])]);
    assert_eq!(seen(&lights, Moment::At(3.0 - 1e-6)), (1.0, Vec3::ONE));
    assert_eq!(seen(&lights, Moment::At(3.0)), (0.0, Vec3::Z));
}

#[test]
fn what_a_change_leads_to_ignores_the_ones_after_it() {
    let lights = track(
        &[light(0)],
        &[
            change(1.0, 5.0, &[strength(0, true, 0.5)]),
            change(2.0, 1.0, &[tint(0, BLUE)]),
            change(3.0, 0.0, &[strength(0, false, 0.5)]),
        ],
    );
    assert_eq!(seen(&lights, Moment::After(0)), (1.0, Vec3::ONE));
    assert_eq!(seen(&lights, Moment::After(1)), (0.5, Vec3::ONE));
    // the first one's fade is still under way when the second's is over
    let (level, color) = seen(&lights, Moment::After(2));
    assert!(level > 0.5 && level < 1.0, "{level}");
    assert_eq!(color, Vec3::Z);
    assert_eq!(seen(&lights, Moment::After(3)).0, 0.0);
}

/// Each light is changed by what is said of it alone.
#[test]
fn a_change_leaves_the_other_lights_as_they_are() {
    let lights = track(&[light(0), light(3)], &[change(1.0, 0.0, &[strength(3, false, 1.0)])]);
    let on: Vec<_> = lights.at(Moment::At(2.0)).iter().map(|l| (l.light.slot, l.light.on)).collect();
    assert_eq!(on, [(0, true), (3, false)]);
}

#[test]
fn a_frame_has_the_lights_as_they_are_then() {
    let red = PlacedLight {
        tint: RED,
        kind: Kind::Spot,
        ..light(0)
    };
    let lights = track(
        &[red],
        &[change(1.0, 2.0, &[tint(0, BLUE)]), change(5.0, 0.0, &[strength(0, false, 1.0)])],
    );
    let frame = |time: f64| lights.frame_lights(Moment::At(time), &STAGE, 7, &|_| None);
    // the same light as one of the user's own, at rest
    let own = PlacedLights::of(vec![red], None).frame_lights(&STAGE, 7, false, &|_| None)[0].light;
    let start = frame(0.0)[0].light;
    same(start.color, own.color);
    assert_eq!((start.position, start.radius), (own.position, own.radius));
    assert!(start.projector.is_some());
    // half way, the exact mix, brightness and all
    same(frame(2.0)[0].light.color, own.color.x * Vec3::new(0.5, 0.0, 0.5));
    assert!(frame(5.0).is_empty(), "off, it takes no shadow map");
    let black = track(
        &[PlacedLight {
            tint: Tint::Rgb([0; 3]),
            ..light(0)
        }],
        &[],
    );
    assert!(black.frame_lights(Moment::At(0.0), &STAGE, 7, &|_| None).is_empty());
}

/// Its place is in the world: three kilometres away nothing of it shines,
/// but what stays with the avatar.
#[test]
fn a_track_played_elsewhere_lights_nothing_there() {
    let with_us = PlacedLight {
        stays: Stays::Avatar,
        position: [2.0, 0.0, 1.0],
        target: [0.0, 0.0, 1.0],
        ..light(1)
    };
    let lights = track(&[light(0), with_us], &[]);
    let shown = |stage: &Stage| {
        let frame = lights.frame_lights(Moment::At(0.0), stage, 7, &|_| None);
        frame.iter().map(|l| l.light.position).collect::<Vec<_>>()
    };
    assert_eq!(shown(&STAGE).len(), 2);
    let away = Stage {
        origin: (ORIGIN.0 + 3072, ORIGIN.1),
        ..STAGE
    };
    assert_eq!(shown(&away), [Vec3::new(130.0, 128.0, 25.0)]);
}

/// A light of the track is not taken for the one of the user's that was
/// there the frame before (`PointLight::source_id`).
#[test]
fn the_ids_of_a_track_are_its_own() {
    let own: Vec<u32> = (0..=u8::MAX).map(|slot| light(slot).source_id()).collect();
    let eight: Vec<_> = (0..8).map(light).collect();
    let frame = track(&eight, &[]).frame_lights(Moment::At(0.0), &STAGE, 7, &|_| None);
    assert_eq!(frame.len(), 8);
    for light in &frame {
        assert!(!own.contains(&light.light.source_id) && is_placed(&light.light));
    }
}

fn view(x: f32) -> Pose {
    Pose::from_view(Vec3::new(x, 0.0, 20.0), Vec3::X, Vec3::Z, 1.0)
}

/// A track of three keyframes, at 0, 3 and 6 seconds.
pub(super) fn three() -> Director {
    let mut d = Director::default();
    for x in [0.0, 10.0, 20.0] {
        d.add_key(view(x));
    }
    d
}

/// The same with one light, which dims at 3 s and comes back at 5 s.
fn lit() -> Director {
    let mut d = three();
    d.track.lights = track(
        &[light(0)],
        &[
            change(3.0, 1.0, &[strength(0, true, 0.5)]),
            change(5.0, 1.0, &[strength(0, true, 1.0)]),
        ],
    );
    d
}

pub(super) fn times(lights: &TrackLights) -> Vec<f64> {
    lights.changes().iter().map(|c| c.time).collect()
}

fn fades(lights: &TrackLights) -> Vec<f32> {
    lights.changes().iter().map(|c| c.fade).collect()
}

#[track_caller]
fn at_times(lights: &TrackLights, expected: &[f64]) {
    let times = times(lights);
    let near = times.len() == expected.len() && times.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-3);
    assert!(near, "{times:?} is not {expected:?}");
}

#[test]
fn the_first_press_makes_the_start_and_a_change_in_one_step() {
    let mut d = three();
    let mut history = History::default();
    history.observe(&d, true);
    d.select(1);
    let around = [PlacedLight { keep: true, ..light(5) }, light(9)];
    assert_eq!(d.add_light_change(&around), Some(1));
    at_times(&d.track.lights, &[0.0, 3.0]);
    assert_eq!(fades(&d.track.lights), [0.0, DEFAULT_FADE]);
    assert_eq!((d.light_change(), d.selected), (Some(1), None));
    // the track's own copies: the same lights, numbered from the first
    let copies: Vec<_> = d.track.lights.lights().iter().map(|l| (l.slot, l.id, l.keep)).collect();
    assert_eq!(copies, [(0, around[0].id, false), (1, around[1].id, false)]);
    history.observe(&d, true);
    assert!(history.undo(&mut d));
    assert!(d.track.lights.is_empty() && !history.can_undo());
    // at the start of the track: the Start alone
    let mut d = three();
    d.select(0);
    assert_eq!(d.add_light_change(&around), Some(0));
    at_times(&d.track.lights, &[0.0]);
    // no light around, none to change
    let mut d = three();
    assert_eq!(d.add_light_change(&[]), None);
    assert!(d.track.lights.is_empty());
}

#[test]
fn pressing_where_a_change_is_selects_it() {
    let mut d = lit();
    d.time = 3.05;
    assert_eq!(d.add_light_change(&[]), Some(1));
    assert_eq!((d.light_change(), d.time), (Some(1), 3.0));
    at_times(&d.track.lights, &[0.0, 3.0, 5.0]);
    // between two others: in its place, and only then
    d.time = 4.0;
    assert_eq!(d.add_light_change(&[]), Some(2));
    at_times(&d.track.lights, &[0.0, 3.0, 4.0, 5.0]);
    assert_eq!(d.track.lights.changes()[2].sets, [], "it changes nothing yet");
}

#[test]
fn the_two_hundred_and_first_is_refused() {
    let mut d = three();
    d.track.lights.begin(&[light(0)]);
    for i in 1..MAX_CHANGES {
        assert_eq!(d.track.lights.add(i as f64, 1.0), Some(i));
    }
    let full = d.track.lights.clone();
    d.time = 0.5;
    assert_eq!(d.add_light_change(&[]), None);
    assert_eq!(d.track.lights, full);
    // on one there is, it still selects it
    d.time = 5.0;
    assert_eq!(d.add_light_change(&[]), Some(5));
}

#[test]
fn a_new_fade_ends_with_the_track() {
    let fade = |time: f32| {
        let mut d = three();
        d.track.set_duration(8.0);
        d.time = time;
        let i = d.add_light_change(&[light(0)]).expect("room");
        d.track.lights.changes()[i].fade
    };
    close(fade(7.6), 0.4);
    // past the end it does not play anyway, until the track goes on
    for time in [2.0, 8.0, 30.0] {
        assert_eq!(fade(time), DEFAULT_FADE, "{time}");
    }
}

#[test]
fn a_change_moves_between_its_neighbours() {
    let mut lights = lit().track.lights;
    assert_eq!(lights.set_time(1, 4.0), 4.0);
    assert!((lights.set_time(1, 9.0) - (5.0 - MIN_GAP)).abs() < 1e-9);
    assert!((lights.set_time(1, -9.0) - MIN_GAP).abs() < 1e-9);
    assert_eq!(lights.set_time(2, 1e9), f64::from(crate::camera::track::MAX_TIME));
    let before = lights.clone();
    lights.set_time(1, f64::NAN);
    assert_eq!(lights.set_time(0, 2.0), 0.0, "the film begins with the Start");
    assert_eq!(lights.set_time(9, 2.0), 0.0);
    assert_eq!(lights, before);
    // three pressed closer than that by a shorter span: none passes another
    let mut close = track(
        &[light(0)],
        &[change(1.0, 0.0, &[]), change(1.02, 0.0, &[]), change(1.04, 0.0, &[])],
    );
    for time in [0.0, 1.03, 5.0] {
        close.set_time(2, time);
        assert!(times(&close).is_sorted_by(|a, b| a < b), "{time}: {:?}", times(&close));
    }
}

#[test]
fn the_later_ones_move_along() {
    let mut lights = lit().track.lights;
    assert_eq!(lights.move_from(1, 4.5), 4.5);
    at_times(&lights, &[0.0, 4.5, 6.5]);
    lights.move_from(1, -5.0);
    at_times(&lights, &[0.0, MIN_GAP, 2.0 + MIN_GAP]);
    let most = f64::from(crate::camera::track::MAX_TIME);
    lights.move_from(1, 1e9);
    at_times(&lights, &[0.0, most - 2.0, most]);
    let before = lights.clone();
    lights.move_from(0, 3.0);
    lights.move_from(1, f64::INFINITY);
    assert_eq!(lights, before);
}

#[test]
fn a_fade_is_set_within_its_bounds() {
    let mut lights = lit().track.lights;
    for (asked, got) in [(2.5, 2.5), (-1.0, 0.0), (1e9, 600.0), (f32::NAN, 600.0)] {
        lights.set_fade(1, asked);
        assert_eq!(lights.changes()[1].fade, got);
    }
    lights.set_fade(0, 2.0);
    assert_eq!(lights.changes()[0].fade, 0.0);
}

#[test]
fn moving_a_keyframe_moves_no_light() {
    let mut d = lit();
    let lights = d.track.lights.clone();
    d.track.set_time(1, 2.0);
    d.track.set_time(2, 9.0);
    d.track.move_times(&[(1, 2.0), (2, 9.0)], 1.0);
    d.track.even_speed();
    d.track.shift(Vec3::splat(256.0));
    d.remove(1);
    d.remove(1);
    assert_eq!(d.track.lights, lights);
}

#[test]
fn a_shorter_span_squeezes_its_changes_and_gives_them_back() {
    let mut d = three();
    let fade = |time| change(time, 0.7, &[strength(0, true, 0.5)]);
    d.track.lights = track(&[light(0)], &[1.0, 3.5, 4.5, 5.9, 6.0, 7.0].map(fade));
    let start = d.track.lights.clone();
    let spans: Vec<f32> = (0..200).map(|i| 3.0 - 2.9 * i as f32 / 199.0).collect();
    for seconds in spans.iter().chain(spans.iter().rev()) {
        d.track.set_span(2, *seconds);
        let times = times(&d.track.lights);
        assert!(times.is_sorted_by(|a, b| a < b), "{seconds}: {times:?}");
        // before the span, still; the third of its way through it; with the
        // keyframe at its end, and after it
        let end = f64::from(d.track.duration());
        for (i, expected) in [(1, 1.0), (2, 3.0 + (end - 3.0) / 6.0), (5, end), (6, end + 1.0)] {
            assert!((times[i] - expected).abs() < 1e-3, "{seconds}: {times:?}");
        }
    }
    at_times(&d.track.lights, &times(&start));
    assert_eq!(fades(&d.track.lights), fades(&start));
}

#[test]
fn the_whole_track_stretched_takes_the_fades_along() {
    let mut d = lit();
    let start = d.track.lights.clone();
    d.track.set_duration(12.0);
    at_times(&d.track.lights, &[0.0, 6.0, 10.0]);
    assert_eq!(fades(&d.track.lights), [0.0, 2.0, 2.0]);
    for seconds in [40.0, 0.7, 3.0, 6.0] {
        d.track.set_duration(seconds);
    }
    at_times(&d.track.lights, &times(&start));
    close(fades(&d.track.lights)[1], 1.0);
    // no further than a fade may take
    d.track.lights.set_fade(1, 500.0);
    d.track.set_duration(12.0);
    assert_eq!(d.track.lights.changes()[1].fade, *FADE.end());
}

#[test]
fn without_its_first_keyframe_the_track_starts_as_the_lights_had_become() {
    let mut d = three();
    d.track.set_time(2, 9.0);
    d.track.set_time(1, 4.0);
    let dark = change(2.0, 4.0, &[strength(0, false, 1.0)]);
    let gone = change(1.0, 0.5, &[tint(0, BLUE)]);
    let later = change(8.0, 1.0, &[strength(0, true, 1.0)]);
    d.track.lights = track(&[light(0)], &[gone, dark, later]);
    let before = d.track.lights.clone();
    d.remove(0);
    let lights = &d.track.lights;
    at_times(lights, &[0.0, MIN_GAP, 4.0]);
    assert_eq!(lights.changes()[0], change(0.0, 0.0, &[]));
    // blue, as it had become, on the way to the dark, and there in time
    assert_eq!(seen(lights, Moment::At(0.0)).1, Vec3::Z);
    close(level(lights, 0.0), 0.2176);
    assert!(level(lights, 1.0) < 0.2 && level(lights, 1.0) > 0.0);
    assert_eq!(level(lights, 2.0), 0.0);
    for time in [2.5, 4.5, 7.0] {
        close(level(lights, time), level(&before, time + 4.0));
    }
}

/// Two fades under way and a change right after the cut: each keeps its
/// place in the order.
#[test]
fn fades_under_way_keep_their_order_before_the_next_change() {
    let mut d = three();
    d.track.set_time(2, 9.0);
    d.track.set_time(1, 4.0);
    let over = change(3.5, 9.0, &[strength(1, true, 0.2), tint(0, BLUE)]);
    let soon = change(4.05, 1.0, &[strength(0, true, 1.0)]);
    d.track.lights = track(
        &[light(0), light(1)],
        &[
            change(1.0, 9.0, &[strength(0, true, 0.5)]),
            change(2.0, 9.0, &[strength(1, false, 1.0)]),
            over,
            soon,
        ],
    );
    d.remove(0);
    // (the second one's side was taken over by the third)
    at_times(&d.track.lights, &[0.0, 0.05 / 3.0, 0.1 / 3.0, 0.05]);
    let sets: Vec<_> = d.track.lights.changes().iter().map(|c| c.sets.len()).collect();
    assert_eq!(sets, [0, 1, 2, 1]);
    for (change, end) in d.track.lights.changes()[1..3].iter().zip([6.0, 8.5]) {
        assert!((change.time + f64::from(change.fade) - end).abs() < 1e-3, "{change:?}");
    }
}

/// A colour's fade goes on in a light that is dark where the track begins now:
/// it comes back in the colour it would have had, off, at 0 and below alike.
#[test]
fn a_colour_goes_on_turning_in_a_light_dark_at_the_new_start() {
    for dark in [strength(0, false, 1.0), strength(0, true, 0.0), strength(0, true, -0.5)] {
        let mut d = three();
        d.track.set_time(2, 9.0);
        d.track.set_time(1, 4.0);
        let red = PlacedLight { tint: RED, ..light(0) };
        let changes = [
            change(1.0, 10.0, &[tint(0, BLUE)]),
            change(2.0, 0.0, &[dark]),
            change(6.0, 0.0, &[strength(0, true, 1.0)]),
        ];
        d.track.lights = track(&[red], &changes);
        d.remove(0);
        let lights = d.track.lights.clone();
        at_times(&lights, &[0.0, MIN_GAP, 2.0]);
        let color = |time: f64| seen(&lights, Moment::At(time)).1;
        let start = color(0.0);
        assert!(start.x > 0.1 && start.z > 0.1, "on its way: {start}");
        assert!(color(2.0).x > 0.05 && color(2.0).z > start.z, "{dark:?}: {}", color(2.0));
        assert!(color(6.9).x > 0.0, "{dark:?}: over when it would have been, {}", color(6.9));
        assert_eq!(color(7.0), Vec3::Z, "{dark:?}");
        // the same once saved and opened, and with the next keyframe gone too
        assert_eq!(back(&d.track), lights, "{dark:?}");
        d.track.lights.begins_at(1.0);
        let again = seen(&d.track.lights, Moment::At(1.0)).1;
        assert!(again.x > 0.05 && again.z > start.z, "{dark:?}: {again}");
    }
}

/// A colour set by hand in the same change is a new one: a dark light has it at
/// once, as any other.
#[test]
fn a_colour_set_by_hand_is_no_longer_the_one_that_went_on() {
    let going = LightSet {
        under_way: true,
        ..tint(0, BLUE)
    };
    let off = PlacedLight {
        on: false,
        tint: RED,
        ..light(0)
    };
    let mut lights = track(&[off], &[change(1.0, 4.0, &[going])]);
    let half = |lights: &TrackLights| seen(lights, Moment::At(3.0)).1;
    assert!(half(&lights).x > 0.0, "{}", half(&lights));
    let before = lights.desk(Moment::After(1), Some(0));
    let mut after = before.clone();
    after.light_mut(0).expect("there").tint = Tint::Rgb([0, 255, 0]);
    lights.edit(1, &before, &after);
    assert_eq!(half(&lights), Vec3::Y);
}

/// A cloud is never below 0: one that was a light below it fades from the 0 it
/// shows, at once, and what it was comes back with its type.
#[test]
fn a_cloud_that_was_below_zero_fades_from_nothing() {
    let was = PlacedLight {
        kind: Kind::Bokeh,
        brightness: -0.5,
        ..light(0)
    };
    let rises = [
        change(1.0, 2.0, &[strength(0, true, 1.0)]),
        change(5.0, 2.0, &[strength(0, true, -0.5)]),
    ];
    let lights = track(&[was], &rises);
    let shown = |lights: &TrackLights, time: f64| lights.at(Moment::At(time))[0].light.strength();
    let plain = track(
        &[PlacedLight { brightness: 0.0, ..was }],
        &[rises[0].clone(), change(5.0, 2.0, &[strength(0, true, 0.0)])],
    );
    for step in 0..=28 {
        let time = f64::from(step) * 0.25;
        close(shown(&lights, time), shown(&plain, time));
    }
    assert!(shown(&lights, 1.5) > 0.001, "it shows from the first quarter");
    // (kept for the light it was)
    for time in [0.0, 8.0] {
        assert_eq!(lights.at(Moment::At(time))[0].light.brightness, -0.5, "{time}");
    }
    let spot = track(&[PlacedLight { kind: Kind::Spot, ..was }], &rises);
    close(shown(&spot, 0.0), -0.5);
    assert!(shown(&spot, 1.5) < 0.0);
}

#[test]
fn the_start_goes_last() {
    let mut lights = lit().track.lights;
    assert!(!lights.remove(0) && !lights.remove(9));
    assert_eq!(lights.changes().len(), 3);
    assert!(lights.remove(1) && lights.remove(1));
    assert!(!lights.is_empty());
    assert!(lights.remove(0));
    assert_eq!(lights, TrackLights::default(), "the lights go with it");
}

#[test]
fn what_is_selected_is_what_is_removed() {
    let mut d = lit();
    d.select_light(1);
    d.remove_selected();
    at_times(&d.track.lights, &[0.0, 5.0]);
    assert_eq!((d.track.len(), d.light), (3, None));
    d.remove_selected();
    assert_eq!((d.track.len(), d.track.lights.changes().len()), (3, 2), "nothing selected");
    d.select(1);
    d.remove_selected();
    assert_eq!((d.track.len(), d.track.lights.changes().len()), (2, 2));
    d.select_light(0);
    d.remove_selected();
    assert_eq!(d.track.lights.changes().len(), 2, "the Start goes last");
}

#[test]
fn clearing_takes_the_lights_and_a_shot_leaves_them() {
    let mut d = lit();
    let lights = d.track.lights.clone();
    let shot = shots::Shot {
        replace: true,
        ..shots::Shot::new(shots::Kind::DollyZoom)
    };
    let here = shots::Here {
        view: view(0.0),
        centre: Vec3::new(9.0, 0.0, 20.0),
        on_target: false,
    };
    let made = shots::make(&shot, &here).expect("shot");
    shots::lay(&mut d, &shot, &made, None).expect("laid");
    assert_eq!((d.track.len(), &d.track.lights), (2, &lights));
    d.select_light(1);
    d.clear();
    assert!(d.track.is_empty() && d.track.lights.is_empty());
    assert_eq!(d.light, None);
}

#[test]
fn one_thing_is_selected_at_a_time() {
    let ways: [(&str, fn(&mut Director)); 5] = [
        ("select", |d| d.select(1)),
        ("toggle", |d| d.toggle(1)),
        ("extend_to", |d| d.extend_to(1)),
        ("focus", |d| d.focus(1)),
        ("add_key", |d| {
            d.add_key(view(40.0));
        }),
    ];
    for (way, select) in ways {
        let mut d = lit();
        d.select(0);
        d.toggle(2);
        d.select_light(1);
        assert_eq!((d.light_change(), d.selection()), (Some(1), vec![]), "{way}");
        // (the second keyframe is where that change is)
        select(&mut d);
        assert_eq!(d.light_change(), None, "{way}");
        d.settle_light();
        assert_eq!(d.light, None, "{way}");
    }
}

#[test]
fn the_playhead_moved_away_lets_go_of_the_change() {
    let mut d = lit();
    d.select_light(1);
    d.time += 0.01;
    d.settle_light();
    assert_eq!(d.light_change(), Some(1), "that is the same place");
    d.time = 3.5;
    assert_eq!(d.light_change(), None);
    d.settle_light();
    d.time = 3.0;
    assert_eq!(d.light_change(), None, "and coming back does not take it again");
    // a change that is not there is none
    d.select_light(7);
    assert_eq!((d.light, d.time), (None, 3.0));
}

#[test]
fn the_playhead_gives_the_light_once_it_moves() {
    let mut d = lit();
    d.start_delay = 1.0;
    d.select_light(1);
    assert_eq!(d.light_moment(), Moment::After(1));
    assert!(d.play());
    assert_eq!(d.light_moment(), Moment::At(3.0), "the light the playback starts from");
    d.tick(1.5);
    d.tick(1.0);
    assert_eq!(d.light_moment(), Moment::At(4.0));
    d.tick(9.0);
    assert!(d.playing());
    assert_eq!(d.light_moment(), Moment::At(6.0), "the last light is held with the last view");
    d.stop();
    d.select_light(1);
    d.scrub(3.0);
    assert_eq!(d.light_moment(), Moment::At(3.0));
    d.settle_light();
    d.end_scrub();
    assert_eq!(d.light_moment(), Moment::At(3.0));
}

#[test]
fn another_track_lets_go_of_the_change() {
    let other = lit().track;
    // loaded: its Start is where the playhead is, and is not selected
    let mut d = lit();
    d.select_light(0);
    d.load(other.clone());
    assert_eq!((d.light, d.light_change()), (None, None));
    // undone and done again: what was selected then
    let mut d = lit();
    let mut history = History::default();
    history.observe(&d, true);
    d.time = 5.5;
    history.observe(&d, true);
    assert_eq!(d.add_light_change(&[]), Some(3));
    history.observe(&d, true);
    history.undo(&mut d);
    assert_eq!((d.light, d.track.lights.changes().len()), (None, 3));
    history.redo(&mut d);
    assert_eq!(d.light_change(), Some(3));
    // a montage: none in its shots, and the one there was once it is over
    d.select_light(1);
    let shots = vec![("A".to_owned(), other.clone()), ("B".to_owned(), other)];
    let mut player = MontagePlayer::start(&mut d, shots).expect("a montage");
    assert_eq!(d.light, None);
    d.start_delay = 0.0;
    assert!(d.play());
    d.light = Some(2);
    d.tick(99.0);
    assert_eq!(player.after_tick(&mut d, 6.0, 0.0), Step::Cut(1));
    assert_eq!((d.light, d.mode), (None, Mode::Playing { wait: 0.0, hold: None }));
    player.finish(&mut d);
    assert_eq!(d.light_change(), Some(1));
}

const NECK: Aim = Aim {
    target: Target::Own,
    joint: crate::director::Joint::Neck,
};

/// `track` as it is saved, then read as an imported file is.
fn sent(track: &Track) -> Result<TrackFile, Refused> {
    let bytes = serde_json::to_vec_pretty(&track.to_file(ORIGIN)).expect("json");
    read_import(&bytes, "Dance.json", "x").map(|read| match read {
        Imported::Track { file, .. } => file,
        Imported::Montage { .. } => panic!("a montage"),
    })
}

/// Those of a track saved in one region and opened in the next.
fn back(track: &Track) -> TrackLights {
    let file = sent(track).expect("a sound file");
    let opened = Track::from_file(&file, (ORIGIN.0 + 256, ORIGIN.1), NECK).expect("track");
    assert_eq!(opened.len(), track.len());
    opened.lights
}

#[test]
fn a_track_comes_back_with_its_lights() {
    let spot = PlacedLight {
        kind: Kind::Spot,
        texture: Some(LightTexture::Gobo(Gobo::Window)),
        roll: 30.0,
        blur: 0.25,
        ..light(1)
    };
    let with_us = PlacedLight {
        kind: Kind::Spot,
        stays: Stays::Avatar,
        texture: Some(LightTexture::Item(Uuid::from_u128(0x17E4))),
        position: [2.0, 0.0, 1.5],
        target: [0.0, 0.0, 1.0],
        tint: Tint::Kelvin(3200.0),
        ..light(2)
    };
    let both = LightSet {
        tint: Some(BLUE),
        ..strength(1, false, 0.7)
    };
    let mut d = three();
    d.track.lights = track(
        &[light(0), spot, with_us],
        &[
            change(1.1, 0.5, &[strength(0, true, 0.25), both]),
            change(2.5, 0.0, &[tint(2, Tint::Kelvin(8000.0))]),
            change(1234.25, 600.0, &[]),
        ],
    );
    assert_eq!(back(&d.track), d.track.lights);
}

#[test]
fn a_track_without_lights_writes_the_same_file_as_before() {
    let text = serde_json::to_string(&three().track.to_file(ORIGIN)).expect("json");
    assert!(!text.contains("lights"), "{text}");
    assert!(back(&three().track).is_empty());
}

/// An image of this PC is none elsewhere, and what a file says of a texture
/// is its item: the asset is looked up at each frame, with the rights held
/// then.
#[test]
fn an_image_of_the_pc_is_not_written() {
    let (image, item) = (Uuid::from_u128(0x10CA1), Uuid::from_u128(0x17E4));
    let spot = |slot, texture| PlacedLight {
        kind: Kind::Spot,
        texture: Some(texture),
        ..light(slot)
    };
    let mut d = three();
    d.track.lights = track(&[spot(0, LightTexture::Local(image)), spot(1, LightTexture::Item(item))], &[]);
    let text = serde_json::to_string(&d.track.to_file(ORIGIN)).expect("json");
    assert!(!text.contains(&image.to_string()) && text.contains(&item.to_string()));
    let textures: Vec<_> = back(&d.track).lights().iter().map(|l| l.texture).collect();
    assert_eq!(textures, [None, Some(LightTexture::Item(item))]);
    assert!(d.track.lights.lights()[0].texture.is_some(), "the track being edited keeps it");
}

#[test]
fn squeezed_changes_come_back_where_they_were() {
    let mut d = three();
    let dims = |time| change(time, 0.5, &[strength(0, true, 0.5)]);
    d.track.lights = track(&[light(0)], &[3.1, 3.7, 4.9, 5.9].map(dims));
    d.track.set_span(2, 0.1);
    let (saved, read) = (times(&d.track.lights), times(&back(&d.track)));
    assert_eq!(saved.len(), read.len());
    assert!(saved.iter().zip(&read).all(|(a, b)| (a - b).abs() < 1e-9), "{saved:?} {read:?}");
    assert!(read.is_sorted_by(|a, b| a < b), "{read:?}");
}

/// A change left past the end goes further still as the track is stretched. It
/// is saved where it is, and there is an end to it.
#[test]
fn a_change_far_past_the_end_is_saved_where_it_is() {
    let mut d = three();
    d.track.lights = track(&[light(0)], &[change(5.0, 0.5, &[strength(0, true, 0.5)])]);
    let far = |d: &Director| (times(&d.track.lights)[1], times(&back(&d.track))[1]);
    let squeeze = |d: &mut Director| {
        for (i, time) in [(1, 0.5), (2, 1.0)] {
            d.track.set_time(i, time);
        }
    };
    squeeze(&mut d);
    d.track.set_duration(1800.0);
    assert_eq!(far(&d), (9000.0, 9000.0));
    for _ in 0..6 {
        squeeze(&mut d);
        d.track.set_duration(3600.0);
    }
    let (now, read) = far(&d);
    assert_eq!(now, read);
    assert!(now <= 1e6, "{now}");
}

/// What a newer viewer writes and this one does not know is left out, and
/// the rest is there.
#[test]
fn an_unknown_type_of_light_leaves_the_rest() {
    let spot = PlacedLight {
        kind: Kind::Spot,
        ..light(1)
    };
    let mut d = three();
    d.track.lights = track(
        &[light(0), spot],
        &[
            change(1.0, 1.0, &[strength(0, true, 0.5), strength(1, true, 0.5)]),
            change(2.0, 1.0, &[tint(1, BLUE), strength(0, false, 0.5)]),
        ],
    );
    let text = serde_json::to_string(&d.track.to_file(ORIGIN)).expect("json");
    let newer = text
        .replace("\"Spot\"", "\"Laser\"")
        .replace("{\"Rgb\":[0,0,255]}", "{\"Hsv\":[1,2]}");
    assert_eq!(newer.matches("Laser").count() + newer.matches("Hsv").count(), 2, "{newer}");
    let file: TrackFile = serde_json::from_str(&newer).expect("json");
    let lights = Track::from_file(&file, ORIGIN, NECK).expect("track").lights;
    // (of a change, what is said of the lights it does know stays)
    let known = [
        change(1.0, 1.0, &[strength(0, true, 0.5)]),
        change(2.0, 1.0, &[strength(0, false, 0.5)]),
    ];
    assert_eq!(lights, track(&[light(0)], &known));
}

#[test]
fn a_damaged_file_is_mended() {
    let nowhere = PlacedLight {
        position: [f64::NAN; 3],
        ..light(1)
    };
    let studio = PlacedLight {
        stays: Stays::Studio,
        ..light(2)
    };
    let adrift = PlacedLight {
        stays: Stays::Avatar,
        position: [1e6, 0.0, 0.0],
        ..light(3)
    };
    let loud = PlacedLight {
        id: Uuid::nil(),
        brightness: 1e9,
        keep: true,
        ..light(0)
    };
    let damaged = TrackLights {
        lights: vec![light(9), loud, light(0), nowhere, studio, adrift],
        changes: vec![
            change(
                5.0,
                -1.0,
                &[
                    strength(0, true, 1e9),
                    strength(0, false, 1.0),
                    strength(1, true, 1.0),
                    tint(7, RED),
                ],
            ),
            change(2.0, 1e9, &[tint(0, Tint::Kelvin(5.0))]),
            change(0.0, 3.0, &[tint(0, BLUE)]),
            change(1e9, 1.0, &[]),
            change(f64::NAN, 1.0, &[]),
        ],
    };
    let mended = damaged.mended().expect("sound now");
    let kept = mended.lights()[0];
    assert_eq!((mended.lights().len(), kept.slot, kept.brightness, kept.keep), (1, 0, 4.0, false));
    assert!(!kept.id.is_nil());
    // what a change at 0 said, the Start says, at once
    assert_eq!(kept.tint, BLUE);
    let expected = track(
        &[kept],
        &[
            change(2.0, 600.0, &[tint(0, Tint::Kelvin(2000.0))]),
            change(5.0, 0.0, &[strength(0, true, 4.0)]),
            change(FARTHEST, 1.0, &[]),
        ],
    );
    assert_eq!(mended, expected);
    assert_eq!(mended.clone().mended(), Some(mended), "once is enough");
    // no change at all: the lights are the Start's
    let still = TrackLights {
        lights: vec![light(0)],
        changes: Vec::new(),
    };
    assert_eq!(still.mended(), Some(track(&[light(0)], &[])));
    assert_eq!(TrackLights::default().mended(), Some(TrackLights::default()));
}

#[test]
fn too_many_lights_or_changes_are_refused() {
    let refused = |lights: TrackLights| {
        let mut d = three();
        d.track.lights = lights;
        assert_eq!(Track::from_file(&d.track.to_file(ORIGIN), ORIGIN, NECK), None);
        sent(&d.track).err()
    };
    let nine: Vec<_> = (0..9).map(light).collect();
    assert_eq!(refused(track(&nine, &[])), Some(Refused::Invalid("studio light count")));
    let many: Vec<_> = (1..=200).map(|i| change(f64::from(i), 1.0, &[])).collect();
    assert_eq!(refused(track(&[light(0)], &many)), Some(Refused::Invalid("light change count")));
}

/// A saved track is always one that can be imported.
#[test]
fn the_fullest_track_can_be_imported_again() {
    let mut d = Director::default();
    let anim = crate::director_keys::AnimRef::new(Uuid::from_u128(u128::MAX / 3), &"n".repeat(63));
    for i in 0..MAX_KEYS {
        let x = i as f32 * 1.234_567;
        let index = d.track.append(view(x)).expect("room");
        d.track.set_aim(
            index,
            KeyAim::On(Aim {
                target: Target::Avatar(Uuid::from_u128(u128::MAX / 7)),
                ..NECK
            }),
        );
        d.track.set_shot(
            index,
            shots::KeyShot {
                ease: shots::Ease::InOut,
                dolly_zoom: true,
                anchor: Some(Vec3::splat(x)),
            },
        );
        d.track.set_extra(
            index,
            crate::director_keys::KeyExtra {
                start: Some(anim),
                stop: Some(anim),
                aperture: Some(1.234_567),
                focus: Some(x),
                hour: Some(12.345_67),
            },
        );
    }
    let lights: Vec<_> = (0..MAX as u8).map(light).collect();
    let sets: Vec<_> = (0..MAX as u8)
        .map(|slot| LightSet {
            tint: Some(Tint::Rgb([200, 201, 202])),
            ..strength(slot, false, 1.234_567)
        })
        .collect();
    let changes: Vec<_> = (1..MAX_CHANGES)
        .map(|i| change(i as f64 * 1.234_567_890_123, 1.234_567, &sets))
        .collect();
    d.track.lights = track(&lights, &changes);
    assert_eq!(back(&d.track).changes().len(), MAX_CHANGES);
}

/// A bokeh light is a light of the track like another, seen and lighting
/// nothing.
#[test]
fn a_bokeh_light_of_the_track_is_seen_as_it_is_then() {
    let cloud = PlacedLight {
        kind: Kind::Bokeh,
        ..light(0)
    };
    let lights = track(&[cloud, light(1)], &[change(3.0, 2.0, &[strength(0, false, 1.0)])]);
    let glows = |time| lights.glows(Moment::At(time), &STAGE);
    let own = PlacedLights::of(vec![cloud], None).glows(&STAGE, false);
    assert!(!own.is_empty());
    let same = |a: &Glow, b: &Glow| (a.which, a.at, a.color) == (b.which, b.at, b.color);
    assert!(glows(0.0).len() == own.len() && glows(0.0).iter().zip(&own).all(|(a, b)| same(a, b)));
    assert!(glows(4.0)[0].color.length() < own[0].color.length() * 0.5);
    assert!(glows(5.0).is_empty());
    assert_eq!(lights.frame_lights(Moment::At(0.0), &STAGE, 7, &|_| None).len(), 1);
}
