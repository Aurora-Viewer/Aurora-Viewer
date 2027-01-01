//! The light of the strokes, as lamps the scene can be drawn with: one every
//! [`SPACING`] along each, as strong as the length it stands for, so that the
//! hand's speed changes nothing. `sum_plan` says which of them a frame draws.

use super::{BrushKind, Stroke};
use crate::snapshot::placed_lights::{FrameLight, Kind, PlacedLight, Space, Tint, tint_linear};
use aurora_render::{PointLight, TrailSegment};
use glam::{DVec3, Vec3};

/// From one lamp to the next along a stroke (m).
pub const SPACING: f64 = 0.05;
/// The most lamps of a painting: past [`SPACING`] times as many metres, they
/// are set further apart.
pub const MAX_LAMPS: usize = 480;
/// The most lamps one frame is lit with.
pub const SHARE: usize = 8;
/// `PointLight::source_id` of the first painted lamp: a studio light's kind
/// of id (`placed_lights::is_placed`), past theirs.
pub const SOURCE_ID: u32 = 1 << 25;
/// The curve between two points of the hand is drawn in pieces of this length
/// (m).
const PIECE: f64 = 0.01;
/// How far from the line a point of a trail may be and be left out (m): less
/// than a pixel of a close-up.
const STRAIGHT: f64 = 0.0005;
/// The longest piece of a trail (m): each end has its distance to the lens, and
/// what is between is drawn as if it went evenly.
const LONGEST: f64 = 0.25;
/// A trail of brightness 1, in the scene's light: past white, for the bloom to
/// make it glow.
pub(super) const TRAIL_LIGHT: f32 = 4.0;
/// A torch's beam from edge to edge (degrees).
const TORCH_BEAM: f32 = 60.0;

/// A light of the painting.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lamp {
    /// Global metres.
    pub at: DVec3,
    pub aim: DVec3,
    /// Linear, its brightness and its share of the stroke included: 1 is a
    /// studio bulb of brightness 1.
    pub color: Vec3,
    pub reach: f32,
    pub torch: bool,
}

/// From one lamp to the next (m) in a painting of `strokes`: twice as far
/// each time there would be more than [`MAX_LAMPS`], for a painting that grows
/// to begin again seldom.
pub fn spacing(strokes: &[Stroke]) -> f64 {
    spacing_of(&smoothed(strokes, false))
}

/// The strokes that show, each with its smoothed path. `drawing`: the last of
/// `strokes` still grows, and gives the part of it that is done.
fn smoothed(strokes: &[Stroke], drawing: bool) -> Vec<(&Stroke, Vec<DVec3>)> {
    let growing = drawing.then(|| strokes.last().map(|s| s.id)).flatten();
    let shown = strokes.iter().filter(|s| !s.hidden);
    shown.map(|s| (s, smooth(&s.path, growing == Some(s.id)))).collect()
}

fn length(path: &[DVec3]) -> f64 {
    path.windows(2).map(|p| p[0].distance(p[1])).sum()
}

fn spacing_of(paths: &[(&Stroke, Vec<DVec3>)]) -> f64 {
    let metres: f64 = paths.iter().map(|(_, path)| length(path)).sum();
    let mut spacing = SPACING;
    // (each stroke may end with a lamp of less than a whole spacing)
    while metres / spacing + paths.len() as f64 > MAX_LAMPS as f64 {
        spacing *= 2.0;
    }
    spacing
}

/// The way through the points of a hand, which come a frame apart: a curve
/// through them (centripetal Catmull-Rom, which makes no loop between points
/// unevenly apart) instead of corners. `growing`: up to the last point but one,
/// which the next point does not move.
pub(super) fn smooth(path: &[DVec3], growing: bool) -> Vec<DVec3> {
    let n = path.len();
    let Some(first) = path.first() else {
        return Vec::new();
    };
    let mut out = vec![*first];
    let spans = if growing { n.saturating_sub(2) } else { n - 1 };
    for i in 0..spans {
        let (p1, p2) = (path[i], path[i + 1]);
        let p0 = if i > 0 { path[i - 1] } else { p1 * 2.0 - p2 };
        let p3 = path.get(i + 2).copied().unwrap_or(p2 * 2.0 - p1);
        let pieces = (p1.distance(p2) / PIECE).ceil().clamp(1.0, 32.0) as usize;
        for k in 1..pieces {
            out.push(between(p0, p1, p2, p3, k as f64 / pieces as f64));
        }
        out.push(p2);
    }
    out
}

/// The point at `t` (0 to 1) from `p1` to `p2` of that curve.
fn between(p0: DVec3, p1: DVec3, p2: DVec3, p3: DVec3, t: f64) -> DVec3 {
    let knot = |a: DVec3, b: DVec3| a.distance(b).sqrt().max(1e-6);
    let (t1, t2) = (knot(p0, p1), knot(p0, p1) + knot(p1, p2));
    let t3 = t2 + knot(p2, p3);
    let t = t1 + (t2 - t1) * t;
    let mix = |a: DVec3, b: DVec3, ta: f64, tb: f64| (a * (tb - t) + b * (t - ta)) / (tb - ta);
    let (a1, a2, a3) = (mix(p0, p1, 0.0, t1), mix(p1, p2, t1, t2), mix(p2, p3, t2, t3));
    mix(mix(a1, a2, 0.0, t2), mix(a2, a3, t1, t3), t1, t2)
}

/// The lamps of the strokes that show, in their order. `drawing`: the last
/// one still grows. Only its part that no longer changes gives lamps then, so
/// that one given stays as it is.
pub fn lamps(strokes: &[Stroke], drawing: bool) -> Vec<Lamp> {
    let spacing = spacing(strokes);
    let growing = drawing.then(|| strokes.last().map(|s| s.id)).flatten();
    let mut lamps = Vec::new();
    for (stroke, path) in smoothed(strokes, drawing) {
        let grows = growing == Some(stroke.id);
        let light = tint_linear(stroke.brush.tint) * stroke.brush.brightness;
        if light.max_element() <= 0.0 {
            continue;
        }
        for (at, metres) in along(&path, spacing, grows) {
            lamps.push(Lamp {
                at,
                aim: stroke.aim,
                color: light * metres as f32,
                reach: stroke.brush.reach,
                torch: stroke.brush.kind == BrushKind::Torch,
            });
        }
    }
    lamps
}

/// The places along `path` in the middle of each `spacing` of it, with the
/// metres each stands for: the last one for what is left, but in a stroke that
/// `grows`. A click, or a stroke shorter than [`SPACING`], counts for that
/// much.
fn along(path: &[DVec3], spacing: f64, grows: bool) -> Vec<(DVec3, f64)> {
    let total = length(path);
    if total < SPACING && !grows {
        return vec![(place(path, total * 0.5), SPACING)];
    }
    // (a length that falls short of a whole spacing by a rounding is whole)
    let whole = (total / spacing + 1e-9).floor() as usize;
    let mut wanted: Vec<(f64, f64)> = (0..whole).map(|k| ((k as f64 + 0.5) * spacing, spacing)).collect();
    let done = whole as f64 * spacing;
    let left = total - done;
    if !grows && left > spacing * 1e-6 {
        wanted.push((done + left * 0.5, left));
    }
    let mut places = Vec::with_capacity(wanted.len());
    let mut walked = 0.0;
    let mut spans = path.windows(2);
    let mut span = spans.next();
    for (s, metres) in wanted {
        while let Some([a, b]) = span {
            let long = a.distance(*b);
            if walked + long >= s && long > 0.0 {
                places.push((a.lerp(*b, (s - walked) / long), metres));
                break;
            }
            walked += long;
            span = spans.next();
        }
    }
    places
}

/// The place `s` metres along `path`.
fn place(path: &[DVec3], s: f64) -> DVec3 {
    let mut walked = 0.0;
    for p in path.windows(2) {
        let long = p[0].distance(p[1]);
        if walked + long >= s && long > 0.0 {
            return p[0].lerp(p[1], (s - walked) / long);
        }
        walked += long;
    }
    path.last().copied().unwrap_or_default()
}

/// [`SHARE`] lamps at most in place of `lamps`, with as much light: what the
/// view is lit with while the camera moves.
pub fn merged(lamps: &[Lamp]) -> Vec<Lamp> {
    if lamps.len() <= SHARE {
        return lamps.to_vec();
    }
    let light = |l: &Lamp| f64::from(l.color.element_sum());
    let share = lamps.iter().map(light).sum::<f64>() / SHARE as f64;
    let mut few: Vec<Lamp> = Vec::with_capacity(SHARE);
    let mut run: Vec<&Lamp> = Vec::new();
    let mut given = 0.0;
    for l in lamps {
        given += light(l);
        run.push(l);
        if few.len() + 1 < SHARE && given >= share * (few.len() + 1) as f64 {
            few.push(one(&run));
            run.clear();
        }
    }
    if !run.is_empty() {
        few.push(one(&run));
    }
    few
}

/// One lamp in place of `run`, where the most of its light is.
fn one(run: &[&Lamp]) -> Lamp {
    let first = run[0];
    let weight = |l: &Lamp| f64::from(l.color.element_sum()).max(1e-9);
    let total: f64 = run.iter().map(|l| weight(l)).sum();
    // (from the first one: a mean of global metres would lose their decimals)
    let mean = |of: fn(&Lamp) -> DVec3| of(first) + run.iter().map(|l| (of(l) - of(first)) * weight(l)).sum::<DVec3>() / total;
    let torches: f64 = run.iter().filter(|l| l.torch).map(|l| weight(l)).sum();
    Lamp {
        at: mean(|l| l.at),
        aim: mean(|l| l.aim),
        color: run.iter().map(|l| l.color).sum(),
        reach: run.iter().map(|l| l.reach).fold(0.0, f32::max),
        torch: torches > total * 0.5,
    }
}

/// `lamp` as the frame's `k`-th painted light, its place in `space`; a
/// torch's round beam is in texture slot `beam`.
pub fn frame_light(lamp: &Lamp, k: usize, space: &Space, beam: u32) -> FrameLight {
    let mut like = PlacedLight {
        kind: if lamp.torch { Kind::Spot } else { Kind::Bulb },
        brightness: 1.0,
        tint: Tint::Rgb([255; 3]),
        reach: lamp.reach,
        beam: TORCH_BEAM,
        position: lamp.at.to_array(),
        ..Default::default()
    };
    like.aim_at(lamp.aim.to_array());
    // (it shines, being white: never without a light)
    let mut light = like.frame_light(space, beam, None).unwrap_or_else(|| dark(k));
    light.light.color *= lamp.color;
    light.light.source_id = SOURCE_ID + k as u32;
    light
}

/// A light that gives none, in the place of the `k`-th: every frame of an
/// exposure has as many (`sum_plan`).
pub fn dark(k: usize) -> FrameLight {
    FrameLight {
        light: PointLight {
            position: Vec3::ZERO,
            radius: 0.01,
            color: Vec3::ZERO,
            falloff: 1.0,
            projector: None,
            source_radius: 0.0,
            source_id: SOURCE_ID + k as u32,
        },
        texture: None,
    }
}

/// Whether a frame's light is one of a light painting.
pub fn is_painted(light: &PointLight) -> bool {
    light.source_id >= SOURCE_ID
}

/// The trails of the strokes that show one, their places in `space`.
pub fn trails(strokes: &[Stroke], space: &Space) -> Vec<TrailSegment> {
    let mut trails = Vec::new();
    for stroke in strokes.iter().filter(|s| !s.hidden && s.brush.trail) {
        let color = tint_linear(stroke.brush.tint) * stroke.brush.trail_brightness * TRAIL_LIGHT;
        if color.max_element() <= 0.0 {
            continue;
        }
        let path: Vec<Vec3> = straightened(&smooth(&stroke.path, false))
            .into_iter()
            .map(|p| space.render(p.to_array()))
            .collect();
        let segment = |a: Vec3, b: Vec3| TrailSegment {
            a,
            b,
            width: stroke.brush.width,
            color,
        };
        match path[..] {
            [at] => trails.push(segment(at, at)),
            _ => trails.extend(path.windows(2).map(|p| segment(p[0], p[1]))),
        }
    }
    trails
}

/// `path` without the points the line between its neighbours passes by
/// ([`STRAIGHT`]): a trail has thousands of them, drawn at every frame. (From one to the
/// other, not past them: where the light turned back is a point of it.)
fn straightened(path: &[DVec3]) -> Vec<DVec3> {
    let Some((first, rest)) = path.split_first() else {
        return Vec::new();
    };
    let mut out = vec![*first];
    let mut from = 0;
    for k in 1..rest.len() {
        // (the points left out since the last one kept, against the line to
        // the next)
        let (a, b) = (path[from], path[k + 1]);
        let way = b - a;
        let share = |p: &DVec3| (*p - a).dot(way) / way.length_squared().max(1e-12);
        let off = |p: &DVec3| p.distance(a + way * share(p).clamp(0.0, 1.0)) > STRAIGHT;
        if path[from + 1..=k].iter().any(off) || a.distance(path[k]) > LONGEST {
            out.push(path[k]);
            from = k;
        }
    }
    out.extend(rest.last());
    out
}

#[cfg(test)]
mod tests {
    use super::super::{Brush, MAX_STROKES, Painting};
    use super::*;
    use crate::snapshot::placed_lights::is_placed;

    const ORIGIN: (u32, u32) = (256_000, 256_000);

    fn at(x: f64) -> DVec3 {
        DVec3::new(256_100.0 + x, 256_128.0, 25.0)
    }

    fn stroke(brush: Brush, points: &[DVec3]) -> Vec<Stroke> {
        let mut p = Painting::default();
        assert!(p.begin(brush, points[0], at(0.0) + DVec3::Y * 2.0));
        for q in &points[1..] {
            p.extend(*q);
        }
        p.end();
        p.strokes().to_vec()
    }

    fn total(lamps: &[Lamp]) -> Vec3 {
        lamps.iter().map(|l| l.color).sum()
    }

    /// A light of brightness 1, whatever a new one starts at.
    fn full() -> Brush {
        Brush {
            brightness: 1.0,
            ..Default::default()
        }
    }

    fn close(a: Vec3, b: Vec3, share: f32) -> bool {
        (a - b).length() <= b.length() * share
    }

    #[test]
    fn a_metre_of_stroke_is_twenty_lamps_and_the_light_of_one() {
        let brush = Brush {
            brightness: 1.5,
            ..Default::default()
        };
        let lamps = lamps(&stroke(brush, &[at(0.0), at(1.0)]), false);
        assert_eq!(lamps.len(), 20);
        for (k, l) in lamps.iter().enumerate() {
            assert!((l.at - at(0.05 * (k as f64 + 0.5))).length() < 1e-6, "{k}: {l:?}");
            assert_eq!((l.reach, l.torch), (3.0, false));
        }
        assert!((total(&lamps) - tint_linear(brush.tint) * 1.5).length() < 1e-4);
    }

    #[test]
    fn what_is_left_at_the_end_gives_its_share() {
        let lamps = lamps(&stroke(full(), &[at(0.0), at(0.12)]), false);
        assert_eq!(lamps.len(), 3);
        assert!((lamps[2].at - at(0.11)).length() < 1e-6);
        assert!(close(total(&lamps), tint_linear(Tint::default()) * 0.12, 1e-3));
    }

    #[test]
    fn a_click_is_five_centimetres_of_light() {
        for path in [vec![at(0.0)], vec![at(0.0), at(0.01)]] {
            let lamps = lamps(&stroke(full(), &path), false);
            assert_eq!(lamps.len(), 1);
            assert!(close(total(&lamps), tint_linear(Tint::default()) * 0.05, 1e-4));
        }
    }

    #[test]
    fn speed_changes_nothing() {
        let curve = |n: usize| -> Vec<DVec3> {
            (0..=n)
                .map(|k| {
                    let t = k as f64 / n as f64 * std::f64::consts::PI;
                    at(0.0) + DVec3::new(t.cos(), 0.0, t.sin())
                })
                .collect()
        };
        let slow = lamps(&stroke(Brush::default(), &curve(300)), false);
        let fast = lamps(&stroke(Brush::default(), &curve(12)), false);
        assert!(close(total(&fast), total(&slow), 0.01), "{} {}", total(&fast), total(&slow));
        // and they go the same way, not across the corners
        for (a, b) in slow.iter().zip(&fast) {
            assert!((a.at - b.at).length() < 0.02, "{a:?} {b:?}");
        }
    }

    #[test]
    fn a_growing_stroke_only_appends() {
        let mut p = Painting::default();
        p.begin(Brush::default(), at(0.0), at(0.0));
        let mut before: Vec<Lamp> = Vec::new();
        for k in 1..200 {
            let t = f64::from(k) * 0.037;
            p.extend(at(t) + DVec3::Z * (t * 3.0).sin() * 0.3);
            let now = lamps(p.strokes(), true);
            assert!(now.len() >= before.len());
            assert_eq!(&now[..before.len()], &before[..], "point {k}");
            before = now;
        }
        assert!(before.len() > 100);
        p.end();
        let done = lamps(p.strokes(), false);
        assert_eq!(&done[..before.len()], &before[..], "its end only adds too");
        assert!(done.len() > before.len());
    }

    #[test]
    fn long_paintings_are_spaced_out() {
        let mut p = Painting::default();
        for k in 0..MAX_STROKES {
            let y = DVec3::Y * k as f64;
            p.begin(full(), at(0.0) + y, at(0.0));
            p.extend(at(2.0) + y);
            p.end();
        }
        let lamps = lamps(p.strokes(), false);
        assert!(lamps.len() <= MAX_LAMPS, "{}", lamps.len());
        assert!(close(total(&lamps), tint_linear(Tint::default()) * 128.0, 0.01));
        assert_eq!(spacing(&p.strokes()[..10]), SPACING, "20 m");
        assert_eq!(spacing(p.strokes()), SPACING * 8.0, "128 m");
    }

    #[test]
    fn hidden_strokes_give_no_light() {
        let mut p = Painting::default();
        for k in 0..2 {
            p.begin(Brush::default(), at(f64::from(k)), at(0.0));
            p.end();
        }
        p.set_hidden(p.strokes()[0].id, true);
        let lamps = lamps(p.strokes(), false);
        assert_eq!(lamps.len(), 1);
        assert_eq!(lamps[0].at, at(1.0));
        assert!(super::lamps(&[], false).is_empty());
    }

    #[test]
    fn merged_lamps_keep_the_light() {
        let mut strokes = stroke(Brush::default(), &[at(0.0), at(12.0)]);
        let red = Brush {
            kind: BrushKind::Torch,
            tint: Tint::Rgb([255, 0, 0]),
            reach: 6.0,
            ..Default::default()
        };
        strokes.extend(stroke(red, &[at(12.0), at(23.0)]));
        let all = lamps(&strokes, false);
        assert_eq!(all.len(), 460);
        let few = merged(&all);
        assert!(few.len() <= SHARE && few.len() > 4, "{}", few.len());
        assert!((total(&few) - total(&all)).length() < 1e-3 * total(&all).length());
        for l in &few {
            assert!(l.at.x >= at(0.0).x && l.at.x <= at(23.0).x);
            assert!((l.at - DVec3::new(l.at.x, at(0.0).y, at(0.0).z)).length() < 1e-6, "{l:?}");
        }
        assert!(!few[0].torch && few[few.len() - 1].torch);
        assert_eq!(few[few.len() - 1].reach, 6.0);
        assert_eq!(merged(&all[..5]), all[..5], "few enough: as they are");
        assert!(merged(&[]).is_empty());
    }

    #[test]
    fn painted_lamps_have_ids_of_their_own() {
        let space = Space::World { origin: ORIGIN };
        let lamp = lamps(&stroke(Brush::default(), &[at(0.0)]), false)[0];
        for k in 0..SHARE {
            for light in [frame_light(&lamp, k, &space, 7), dark(k)] {
                assert_eq!(light.light.source_id, (1 << 25) + k as u32);
                assert!(is_placed(&light.light));
            }
        }
        for slot in 0..=u8::MAX {
            let studio = PlacedLight {
                slot,
                ..Default::default()
            };
            assert!(studio.source_id() < 1 << 25);
        }
    }

    #[test]
    fn a_trail_follows_the_stroke_to_the_hand() {
        let space = Space::World { origin: ORIGIN };
        let brush = Brush {
            trail_brightness: 2.0,
            width: 0.05,
            ..Default::default()
        };
        let strokes = stroke(brush, &[at(0.0), at(0.5), at(1.0)]);
        let trail = trails(&strokes, &space);
        assert_eq!(trail[0].a, space.render(at(0.0).to_array()));
        assert_eq!(trail[trail.len() - 1].b, space.render(at(1.0).to_array()));
        for (k, s) in trail.iter().enumerate() {
            assert!(k == 0 || s.a == trail[k - 1].b, "one line");
            assert_eq!(s.width, 0.05);
            assert!((s.color - tint_linear(brush.tint) * 2.0 * TRAIL_LIGHT).length() < 1e-5);
        }
        // straight, it takes no more pieces than its points
        assert!(trail.len() <= 60, "{}", trail.len());
        // a click is a dot
        let dot = trails(&stroke(brush, &[at(0.0)]), &space);
        assert_eq!(dot.len(), 1);
        assert_eq!(dot[0].a, dot[0].b);
    }

    /// There and back along one line: the trail goes as far as the light did.
    #[test]
    fn a_trail_goes_back_the_way_it_came() {
        let space = Space::World { origin: ORIGIN };
        let brush = Brush {
            trail: true,
            ..Default::default()
        };
        let there: Vec<DVec3> = (0..=10).map(|k| at(f64::from(k) * 0.05)).collect();
        let back: Vec<DVec3> = there.iter().rev().copied().collect();
        let ends = |points: &[DVec3]| {
            let trail = trails(&stroke(brush, points), &space);
            let x = trail.iter().flat_map(|s| [s.a, s.b]).map(|p| p.x);
            x.fold((f32::MAX, f32::MIN), |(l, h), x| (l.min(x), h.max(x)))
        };
        let (from, to) = ends(&there);
        assert!((to - from - 0.5).abs() < 1e-3);
        assert_eq!(ends(&[there, back[1..].to_vec()].concat()), (from, to));
    }

    #[test]
    fn a_stroke_that_gives_no_light_has_no_lamp() {
        let dark = Brush {
            brightness: 0.0,
            ..Default::default()
        };
        assert!(lamps(&stroke(dark, &[at(0.0), at(1.0)]), false).is_empty());
    }

    #[test]
    fn a_hidden_stroke_or_one_without_its_trail_has_no_segment() {
        let space = Space::World { origin: ORIGIN };
        let mut p = Painting::default();
        for trail in [true, false, true] {
            let brush = Brush {
                trail,
                ..Default::default()
            };
            p.begin(brush, at(0.0), at(0.0));
            p.extend(at(0.1));
            p.end();
        }
        let both = trails(p.strokes(), &space).len();
        p.set_hidden(p.strokes()[0].id, true);
        assert_eq!(trails(p.strokes(), &space).len() * 2, both);
        p.set_hidden(p.strokes()[2].id, true);
        assert!(trails(p.strokes(), &space).is_empty());
    }

    #[test]
    fn a_lamp_lights_like_a_studio_light() {
        let space = Space::World { origin: ORIGIN };
        let orb = Lamp {
            at: at(0.0),
            aim: at(2.0),
            color: Vec3::new(0.5, 0.25, 0.125),
            reach: 3.0,
            torch: false,
        };
        let light = frame_light(&orb, 0, &space, 7).light;
        let bulb = PlacedLight {
            position: orb.at.to_array(),
            target: orb.aim.to_array(),
            brightness: 1.0,
            tint: Tint::Rgb([255; 3]),
            reach: 3.0,
            ..Default::default()
        };
        let like = bulb.frame_light(&space, 7, None).expect("a light").light;
        assert_eq!(
            (light.position, light.radius, light.falloff),
            (like.position, like.radius, like.falloff)
        );
        assert!((light.color - like.color * orb.color).length() < 1e-5);
        assert!(light.projector.is_none());
        let torch = frame_light(&Lamp { torch: true, ..orb }, 1, &space, 7).light;
        let p = torch.projector.expect("a beam");
        assert_eq!(p.texture, 7);
        assert!((p.direction - Vec3::X).length() < 1e-4, "{}", p.direction);
        // on its very subject, it still points somewhere
        let on = frame_light(
            &Lamp {
                torch: true,
                aim: orb.at,
                ..orb
            },
            1,
            &space,
            7,
        )
        .light;
        assert!(on.projector.expect("a beam").direction.is_finite());
        let dark = dark(3).light;
        assert_eq!(dark.color, Vec3::ZERO);
        assert!(dark.projector.is_none() && dark.position.is_finite());
    }
}
