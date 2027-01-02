use aurora_cloth::figure::{Figure, HEAD_BIT, MOTIONS, Motion};
use aurora_cloth::grid::Grid;
use aurora_cloth::math::*;
use aurora_cloth::probe::{Clipping, clipping};

fn run(motion: Motion, contact: bool, secs: f32, fps: f32) -> (Figure, Clipping) {
    let mut f = Figure::new(motion, 170);
    (f.engine.layer_contact, f.engine.hair_contact) = (contact, contact);
    let mut sum = Clipping::default();
    for k in 0..(secs * fps) as u32 {
        f.frame(1.0 / fps);
        if f.time > 1.0 && k.is_multiple_of(5) {
            let c = clipping(&f.engine, HEAD_BIT);
            sum.layers += c.layers;
            sum.hair_cloth += c.hair_cloth;
            sum.lift = c.lift;
            sum.touch += c.touch;
        }
    }
    (f, sum)
}

#[test]
fn layers_keep_their_order() {
    let (off, on) = (run(Motion::Run, false, 2.5, 60.0).1, run(Motion::Run, true, 2.5, 60.0).1);
    assert!(off.layers > 500.0, "the test must clip without contact: {off:?}");
    assert!(on.layers < off.layers * 0.05, "{on:?} against {off:?}");
}

#[test]
fn hair_hangs_and_rests_on_clothes() {
    let (off, on) = (run(Motion::Head, false, 2.5, 60.0).1, run(Motion::Head, true, 2.5, 60.0).1);
    assert!(on.lift.abs() < 0.05, "hair flies: {on:?}");
    assert!(on.touch > 500.0, "nothing rests: {on:?}");
    assert!(off.hair_cloth > 500.0, "the hair must reach the clothes without contact: {off:?}");
    assert!(on.hair_cloth < off.hair_cloth * 0.15, "{on:?} against {off:?}");
}

#[test]
fn hair_stays_out_of_her_body() {
    for (_, motion) in MOTIONS {
        let mut f = Figure::new(motion, 200);
        let (mut inside, mut of, mut frames) = (0.0, 0.0, 0);
        for k in 0..180 {
            f.frame(1.0 / 60.0);
            if k % 10 == 0 {
                let c = clipping(&f.engine, HEAD_BIT);
                (inside, of, frames) = (inside + c.hair_body, of + c.of_hair, frames + 1);
            }
        }
        assert!(inside < 0.005 * of, "{motion:?}: {inside} of {of} in {frames} frames");
    }
}

#[test]
fn jumps_and_bad_frame_times_recover() {
    let mut f = Figure::new(Motion::Walk, 60);
    for dt in [1.0 / 60.0, 0.0, -1.0, 5.0, 0.001, 0.05] {
        f.frame(dt);
    }
    let before = f.engine.resets;
    f.offset[0] += 50.0;
    f.frame(1.0 / 60.0);
    assert_eq!(f.engine.resets, before + 1);
    f.engine.hair.x[20] = [f32::NAN; 3];
    for _ in 0..30 {
        f.frame(1.0 / 60.0);
    }
    assert!(
        f.engine
            .hair
            .x
            .iter()
            .chain(f.engine.layers.iter().flat_map(|l| &l.x))
            .flatten()
            .all(|v| v.is_finite())
    );
}

#[test]
fn moving_the_origin_changes_no_speed() {
    let mut f = Figure::new(Motion::Spin, 60);
    for _ in 0..30 {
        f.frame(1.0 / 60.0);
    }
    // small enough that the figure does not move the origin back itself
    let was = f.engine.layers[1].x.clone();
    f.engine.shift([1.5, -1.0, 0.0]);
    f.offset = sub(f.offset, [1.5, -1.0, 0.0]);
    let resets = f.engine.resets;
    f.frame(1.0 / 60.0);
    let far = f.engine.layers[1]
        .x
        .iter()
        .zip(&was)
        .map(|(a, b)| len(sub(add(*a, [1.5, -1.0, 0.0]), *b)))
        .fold(0.0, f32::max);
    assert!(far < 0.12, "a point moved {far} m in one frame");
    assert_eq!(f.engine.resets, resets);
}

#[test]
fn grid_finds_every_neighbour() {
    let mut seed = 1u32;
    let mut rnd = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as f32 / (1 << 24) as f32 - 0.5
    };
    let p: Vec<V3> = (0..500).map(|_| [rnd(), rnd(), rnd()]).collect();
    let mut g = Grid::default();
    g.points(&p, 0.1);
    for a in &p {
        let mut found = vec![false; p.len()];
        g.near(*a, |i| found[i as usize] = true);
        for (i, b) in p.iter().enumerate() {
            assert!(found[i] || dist2(*a, *b) >= 0.01);
        }
    }
}

#[test]
fn a_rebuilt_net_goes_on_where_it_was() {
    let mut f = Figure::new(Motion::Walk, 30);
    for _ in 0..90 {
        f.frame(1.0 / 60.0);
    }
    let e = &mut f.engine;
    let was = e.state(1);
    assert!(was.iter().any(|s| len(s.0) > 0.005), "nothing had moved");
    e.reset();
    e.set_state(1, &was);
    // a held point goes with its pose, whatever it did before
    for ((a, b), &hold) in e.state(1).iter().zip(&was).zip(&e.layers[1].hold) {
        assert!(dist2(a.0, b.0) < 1e-8 && (hold >= 1.0 || dist2(a.1, b.1) < 1e-2), "{a:?} {b:?}");
    }
    // a pose that jumps takes the cloth along, at rest
    for l in &mut e.layers {
        l.to.iter_mut().for_each(|p| p[0] += 1.0);
    }
    e.follow();
    for (a, b) in e.state(1).iter().zip(&was) {
        assert!(dist2(a.0, b.0) < 1e-8 && len(a.1) < 1e-3, "{a:?} {b:?}");
    }
}

#[test]
fn a_slow_frame_takes_few_steps_and_stays_calm() {
    let mut f = Figure::new(Motion::Walk, 30);
    f.engine.most_steps = 8;
    for _ in 0..40 {
        f.frame(0.06);
    }
    let off = f.engine.state(1).iter().fold(0.0f32, |m, s| m.max(len(s.0)));
    assert!(f.engine.resets < 2 && off < 0.35, "{off} m off, {} resets", f.engine.resets);
}

#[test]
fn a_coarse_net_is_found_too() {
    // a large garment gets a net with points 10 cm apart
    let n = 12u32;
    let x: Vec<V3> = (0..n * n)
        .map(|i| [(i % n) as f32 * 0.1, (i / n) as f32 * 0.1, (i as f32).sin() * 0.02])
        .collect();
    let tris: Vec<[u32; 3]> = (0..n * n)
        .filter(|i| i % n < n - 1 && i / n < n - 1)
        .flat_map(|i| [[i, i + 1, i + n], [i + 1, i + n + 1, i + n]])
        .collect();
    let reach = 0.025;
    let mut g = Grid::default();
    g.triangles(&x, &tris, reach);
    for i in 0..2500 {
        let p = [(i % 50) as f32 * 0.022, (i / 50) as f32 * 0.022, 0.01];
        let mut found = vec![false; tris.len()];
        g.closer(p, reach, |t| {
            found[t as usize] = true;
            reach
        });
        for (t, &found) in found.iter().enumerate() {
            assert!(found || g.beyond(t as u32, p, reach), "triangle {t} missed from {p:?}");
        }
    }
}

#[test]
fn an_awkward_skirt_stays_outside_the_trousers() {
    let worst = |contact| {
        let mut f = Figure::dressed(Motion::Run, 30, true);
        f.engine.layer_contact = contact;
        let (mut x, mut sum) = (Vec::new(), 0.0);
        for k in 0..150u32 {
            f.frame(1.0 / 60.0);
            if k > 60 && k.is_multiple_of(5) {
                let tris = f.drawn(1, &mut x).to_vec();
                sum += aurora_cloth::probe::drawn_clipping(&f.engine, 0, &x, &tris)[0];
            }
        }
        sum
    };
    let (off, on) = (worst(false), worst(true));
    assert!(off > 0.1, "the test must clip without contact: {off}");
    assert!(on < off * 0.1, "{on} against {off}");
}

#[test]
fn every_motion_has_a_name() {
    assert_eq!(MOTIONS.map(|m| m.0), ["walk", "run", "spin", "kick", "head"]);
}

#[test]
fn the_net_faces_away_from_the_figure() {
    let f = Figure::dressed(Motion::Walk, 30, true);
    let l = &f.engine.layers[1];
    let inward = l.tris.iter().filter(|t| {
        let [a, b, c] = t.map(|i| l.to[i as usize]);
        let m = add(add(a, b), c);
        dot(cross(sub(b, a), sub(c, a)), [m[0], m[1], 0.0]) < 0.0
    });
    assert_eq!(inward.count(), 0);
}

#[test]
fn common_frame_rates_do_not_shake() {
    use aurora_cloth::{Engine, Hair, Layer};
    // a free strip carried along at a steady speed settles to a steady shape at any frame rate
    for fps in [60.0f32, 90.0, 144.0, 165.0] {
        let rest: Vec<V3> = (0..20).map(|i| [(i % 2) as f32 * 0.03, 0.0, 1.0 - (i / 2) as f32 * 0.03]).collect();
        let tris = (0..9u32)
            .flat_map(|r| [[2 * r, 2 * r + 2, 2 * r + 1], [2 * r + 1, 2 * r + 2, 2 * r + 3]])
            .collect();
        let hold = (0..20).map(|i| if i < 2 { 1.0 } else { 0.0 }).collect();
        let cloth = Layer::new("strip", rest.clone(), tris, hold);
        let hair: Vec<V3> = (0..4).map(|i| [1.0, 0.0, 1.0 - i as f32 * 0.02]).collect();
        let body = vec![aurora_cloth::Capsule {
            a: [3.0, 0.0, 0.0],
            b: [3.0, 0.0, 1.0],
            r: 0.1,
        }];
        let mut e = Engine::new(vec![cloth], Hair::new(4, hair.clone()), body.clone());
        let (mut was, mut before, mut worst) = (0.0, 0.0, 0.0f32);
        for k in 1..(4.0 * fps) as u32 {
            let moved = [2.0 * k as f32 / fps, 0.0, 0.0];
            e.layers[0].to = rest.iter().map(|p| add(*p, moved)).collect();
            e.hair.to = hair.iter().map(|p| add(*p, moved)).collect();
            (e.body_to[0].a, e.body_to[0].b) = (add(body[0].a, moved), add(body[0].b, moved));
            e.advance(1.0 / fps);
            let off = e.layers[0].x[19][0] - e.layers[0].to[19][0];
            if k as f32 > 3.0 * fps {
                worst = worst.max((off - 2.0 * was + before).abs());
                assert!(off.abs() < 0.01, "{fps} fps: trails {off} m without wind");
            }
            (before, was) = (was, off);
        }
        assert!(worst < 0.0005, "{fps} fps: shakes {worst} m");
    }
}

#[test]
fn seams_stay_closed_and_loose_parts_stay_on() {
    use aurora_cloth::{Engine, Hair, Layer};
    // two quads with their own copies of the shared edge, and a separate triangle nobody holds
    let rest: Vec<V3> = vec![
        [0.0, 0.0, 1.0],
        [0.1, 0.0, 1.0],
        [0.0, 0.0, 0.9],
        [0.1, 0.0, 0.9],
        [0.1, 0.0, 1.0],
        [0.2, 0.0, 1.0],
        [0.1, 0.0, 0.9],
        [0.2, 0.0, 0.9],
        [0.5, 0.0, 1.0],
        [0.55, 0.0, 1.0],
        [0.5, 0.0, 0.95],
    ];
    let tris = vec![[0, 2, 1], [1, 2, 3], [4, 6, 5], [5, 6, 7], [8, 10, 9]];
    let hold = rest.iter().map(|p| if p[2] == 1.0 && p[0] < 0.3 { 1.0 } else { 0.0 }).collect();
    let cloth = Layer::new("patch", rest.clone(), tris, hold);
    let hair = Hair::new(4, (0..4).map(|i| [1.0, 0.0, 1.0 - i as f32 * 0.02]).collect());
    let mut e = Engine::new(vec![cloth], hair, Vec::new());
    e.wind = [0.0, 6.0, 0.0];
    for _ in 0..180 {
        e.advance(1.0 / 60.0);
    }
    let x = &e.layers[0].x;
    assert_eq!(x[3], x[6], "the seam opened");
    assert!(x[3][1] > 0.01, "the cloth must still move: {:?}", x[3]);
    for i in 8..11 {
        assert!(len(sub(x[i], rest[i])) < 1e-4, "the loose part moved to {:?}", x[i]);
    }
}
