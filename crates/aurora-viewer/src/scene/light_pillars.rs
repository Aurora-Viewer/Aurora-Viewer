//! Aurora Weather's light pillars (weather/pillars.rs; Aurora's own): a
//! tall, faint beam upright over each lamp around, at night.
//!
//! The lamps are the world's real lights, point lights and projectors: a
//! face that only glows or is full bright has none, and neither has a light
//! worn by an avatar (each face light of a crowd would raise a beam). They
//! are chosen apart from the frame's light list (`lights.rs`), four times a
//! second: that list keeps the lights that reach the view, and a lamp just
//! under the screen's edge, or too far to light anything seen, still has its
//! pillar in sight. Lamps close together share the strongest one's, and one
//! under a roof has none ([`sky_over`], a few lamps a frame, remembered) and
//! takes nobody's place: it is only looked at again now and then.
//!
//! In nature a pillar is no beam standing over the lamp: crystals all along
//! the way mirror it, each at the height where its tilt sends the light to
//! the eye. So it is upright from wherever it is seen, and its height is an
//! angle: drawn over the lamp, it is made as tall as that angle asks at the
//! lamp's distance. Right under a lamp, or over it, there is nothing to see.
//!
//! Each is one quad of the particle pass (`particle_flags::PILLAR`), hidden
//! by what stands in front; nothing is made or run while they are off.

use super::Scene;
use super::lights::{gives_light, worn};
use crate::weather::pillars::PillarLook;
use crate::world::World;
use aurora_render::{ParticleInstance, particle_flags};
use glam::Vec3;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// How often the lamps are chosen.
const CHOOSE_EVERY: Duration = Duration::from_millis(250);
/// Lamps this near one another, seen from above, share one pillar (m).
const SHARED: f32 = 2.0;
/// A lamp fainter than this has none (`strength`): fairy lights, a candle.
const WEAKEST: f32 = 0.15;
/// How long one takes to come or go (s).
const FADE: f32 = 1.2;
/// What a lamp that has its pillar weighs more than one that has none, for
/// two alike not to trade it back and forth.
const KEPT: f32 = 1.2;
/// The lamps whose roof is looked for in one frame, at most.
const ROOF_TESTS: usize = 3;
/// A roof is looked for again after this long, or once the lamp has moved
/// this far (m): doors open, houses are rezzed, boats sail under bridges.
const ROOF_AGAIN: Duration = Duration::from_secs(10);
const ROOF_MOVED: f32 = 0.5;
/// How far up a roof covers a lamp (m).
const ROOF_REACH: f32 = 40.0;
/// How far over a lamp its own hood may be (m), which is no roof.
const HOOD: f32 = 1.5;
/// How far around the lamp the sky is looked for (m).
const AROUND: f32 = 1.2;
/// The clock of the shimmer starts again after this long (s): a whole
/// number of both its waves (`shimmer`).
const SHIMMER_LOOP: f32 = 10.0 * std::f32::consts::TAU;

/// The view the pillars are drawn for.
#[derive(Clone, Copy)]
pub struct PillarView {
    pub eye: Vec3,
    /// The draw distance: a lamp past it has none.
    pub range: f32,
    /// How dark the sky is, 0 (day) to 1 (`aurora_render::night`).
    pub night: f32,
    pub now: Instant,
    /// Seconds since the last frame: 0 in the later parts of one photo,
    /// which must show what the first did.
    pub dt: f32,
    /// The same for what moves in the world: 0 while it is frozen.
    pub world_dt: f32,
}

/// A light that may have a pillar.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Lamp {
    at: Vec3,
    /// Its hue (linear, its strongest channel 1).
    hue: Vec3,
    strength: f32,
    /// Half the diagonal of its prim (m).
    size: f32,
}

/// What a lamp's pillar is worth, from its light's colour, intensity and
/// radius: 1 for a white street lamp of 8 m at full intensity.
fn strength(color: [f32; 4], radius: f32) -> f32 {
    let brightest = color[0].max(color[1]).max(color[2]);
    (brightest * color[3]).clamp(0.0, 1.0).sqrt() * (radius / 8.0).clamp(0.0, 1.25)
}

/// A lamp chosen, or one whose pillar still fades.
#[derive(Debug, Clone)]
struct Pillar {
    idx: usize,
    lamp: Lamp,
    chosen: bool,
    /// The sky is open over it: None until looked at.
    open: Option<bool>,
    /// Where it was and when, the last time a roof was looked for.
    looked: Option<(Vec3, Instant)>,
    fade: f32,
}

impl Pillar {
    fn new(idx: usize, lamp: Lamp) -> Pillar {
        Pillar {
            idx,
            lamp,
            chosen: true,
            open: None,
            looked: None,
            fade: 0.0,
        }
    }

    /// Whether a roof was never looked for over it.
    fn is_new(&self) -> bool {
        self.chosen && self.looked.is_none()
    }

    /// Whether a roof is to be looked for (again): the `new` lamps first,
    /// or a mall's hundreds, looked at again, would keep one waiting.
    fn look_due(&self, now: Instant, new: bool) -> bool {
        let Some((at, when)) = self.looked else {
            return self.chosen;
        };
        self.chosen && !new && (now.saturating_duration_since(when) >= ROOF_AGAIN || at.distance(self.lamp.at) > ROOF_MOVED)
    }

    /// A step of its coming or going.
    fn step(&mut self, dt: f32) {
        let shown = self.chosen && self.open == Some(true);
        let step = dt / FADE;
        self.fade = if shown {
            (self.fade + step).min(1.0)
        } else {
            (self.fade - step).max(0.0)
        };
    }
}

/// The lamps that have a pillar, by their object.
#[derive(Default)]
pub struct LightPillars {
    pillars: HashMap<Uuid, Pillar>,
    chosen_at: Option<Instant>,
    /// The shimmer's clock (s).
    clock: f32,
}

impl LightPillars {
    /// The agent changed region: the world's coordinates moved by `shift`.
    pub fn shift(&mut self, shift: Vec3) {
        for p in self.pillars.values_mut() {
            p.lamp.at += shift;
            if let Some((at, _)) = &mut p.looked {
                *at += shift;
            }
        }
    }

    /// The lamps found around become those that have a pillar: the ones
    /// kept go on as they are, the new ones come in, the others fade. Those
    /// known to be under a roof stay too, beside the others: a mall's lamps
    /// neither fill the count nor hide the one at its door.
    fn choose(&mut self, found: Vec<(Uuid, usize, Lamp)>, eye: Vec3, most: usize) {
        let roofed = |id: &Uuid| self.pillars.get(id).is_some_and(|p| p.open == Some(false));
        let (under, found): (Vec<_>, Vec<_>) = found.into_iter().partition(|(id, ..)| roofed(id));
        let kept = |id: &Uuid| self.pillars.get(id).is_some_and(|p| p.chosen);
        let chosen = choose(found, eye, most, kept);
        for p in self.pillars.values_mut() {
            p.chosen = false;
        }
        for (id, idx, lamp) in under.into_iter().chain(chosen) {
            let p = self.pillars.entry(id).or_insert_with(|| Pillar::new(idx, lamp));
            (p.idx, p.lamp, p.chosen) = (idx, lamp, true);
        }
    }
}

/// The lamps that have a pillar, `most` of them: the strongest and nearest
/// first, those `kept` from the last time a little ahead, each taking in the
/// lamps around it (`SHARED`).
fn choose(mut found: Vec<(Uuid, usize, Lamp)>, eye: Vec3, most: usize, kept: impl Fn(&Uuid) -> bool) -> Vec<(Uuid, usize, Lamp)> {
    let weight = |(id, _, lamp): &(Uuid, usize, Lamp)| {
        let near = 1.0 / (1.0 + lamp.at.distance(eye) / 80.0);
        lamp.strength * near * if kept(id) { KEPT } else { 1.0 }
    };
    // (each weight once: the lamps of a busy region are hundreds)
    let mut order: Vec<(f32, usize)> = found.iter().enumerate().map(|(i, l)| (weight(l), i)).collect();
    order.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then(found[a.1].1.cmp(&found[b.1].1)));
    let mut chosen: Vec<usize> = Vec::new();
    for (_, i) in order {
        if chosen.len() >= most {
            break;
        }
        let at = found[i].2.at.truncate();
        if chosen
            .iter()
            .all(|&c| found[c].2.at.truncate().distance_squared(at) > SHARED * SHARED)
        {
            chosen.push(i);
        }
    }
    chosen.sort_unstable();
    let mut next = 0;
    let mut i = 0;
    found.retain(|_| {
        let keep = chosen.get(next) == Some(&i);
        next += usize::from(keep);
        i += 1;
        keep
    });
    found
}

/// Whether the sky is open over a lamp at `at`, its prim `size` from its
/// centre to a corner. `covered`: something solid within a distance straight
/// above a point. Straight up past the lamp's own hood nothing may be, and
/// the sky must be open too on two sides at least of the four around it: a
/// hood is narrow, where a ceiling just over the lamp covers it all round.
fn sky_over(at: Vec3, size: f32, covered: impl Fn(Vec3, f32) -> bool) -> bool {
    let over = HOOD.max(size + 0.1).min(10.0);
    if covered(at + Vec3::Z * over, ROOF_REACH - over) {
        return false;
    }
    let out = AROUND.max(size + 0.2).min(4.0);
    let open = [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y]
        .into_iter()
        .filter(|side| !covered(at + *side * out, ROOF_REACH))
        .take(2)
        .count();
    open == 2
}

/// How a lamp's pillar wavers (about 1): slowly, each in its own time, as
/// the crystals drift through it. `clock` in seconds, under `SHIMMER_LOOP`.
fn shimmer(id: &Uuid, clock: f32) -> f32 {
    let own = (id.as_u128() % 4096) as f32 / 4096.0 * std::f32::consts::TAU;
    1.0 + 0.09 * (clock * 0.7 + own).sin() + 0.05 * (clock * 1.9 + own * 3.0).sin()
}

fn smoothstep(from: f32, to: f32, v: f32) -> f32 {
    let t = ((v - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The brightest a pillar's core gets over a lamp of strength 1, at the
/// Brightness slider's middle (scene light: a full bright white face is 1).
const PEAK: f32 = 0.16;

/// The quad of a pillar over `lamp`, `lit` of it shown (its fade and its
/// shimmer), None where there is nothing to see.
fn quad(lamp: &Lamp, lit: f32, look: &PillarLook, view: &PillarView) -> Option<ParticleInstance> {
    let to = lamp.at - view.eye;
    let (dist, flat) = (to.length(), to.truncate().length());
    // none right at the lamp, nor from under or over it
    let near = smoothstep(3.0, 10.0, dist);
    let level = 1.0 - smoothstep(0.55, 0.9, to.z.abs() / dist.max(1e-3));
    // and it goes with the lamp, at the end of the draw distance
    let far = 1.0 - smoothstep(0.85, 1.0, dist / view.range.max(1.0));
    let light = PEAK * look.gain * view.night * lamp.strength * lit * near * level * far;
    if !light.is_finite() || light < 0.002 {
        return None;
    }
    // (a few metres more, for a near lamp's not to be a stub)
    let height = look.rise * (flat + 12.0);
    // about as wide as its lamp with the halo around it, and half a degree
    // more
    let width = 0.12 + lamp.size.min(0.4) * 0.6 + 0.009 * flat;
    // the crystals whiten the light a little
    let hue = lamp.hue.lerp(Vec3::ONE, 0.15);
    let rgb = hue
        .to_array()
        .map(|c| (crate::build::ui::common::linear_to_srgb(c).clamp(0.0, 1.0) * 255.0).round() as u8);
    Some(ParticleInstance {
        pos: (lamp.at + Vec3::Z * (height * 0.5)).to_array(),
        texture: 0,
        size: [width, height],
        flags: particle_flags::EMISSIVE | particle_flags::ADDITIVE | particle_flags::AXIS | particle_flags::PILLAR,
        color: [rgb[0], rgb[1], rgb[2], 255],
        axis: [0.0, 0.0, height],
        // the shader multiplies the colour by 1 + 2 * glow: in a float, its
        // brightness has no steps
        glow: (light - 1.0) * 0.5,
        ..Default::default()
    })
}

impl Scene {
    /// The light pillars of this frame, added to its particles.
    pub fn draw_light_pillars(&mut self, world: &World, look: Option<PillarLook>, view: &PillarView, out: &mut Vec<ParticleInstance>) {
        let mut state = std::mem::take(&mut self.light_pillars);
        // off, or by day: nothing is kept
        let Some(look) = look.filter(|_| view.night > 0.0) else {
            return;
        };
        let still = view.dt <= 0.0;
        if !still {
            if state
                .chosen_at
                .is_none_or(|at| view.now.saturating_duration_since(at) >= CHOOSE_EVERY)
            {
                state.chosen_at = Some(view.now);
                state.choose(self.pillar_lamps(world, view), view.eye, look.most);
            }
            let mut looks = ROOF_TESTS;
            let new = state.pillars.values().any(Pillar::is_new);
            for (id, p) in &mut state.pillars {
                if !p.chosen {
                    p.step(view.dt);
                    continue;
                }
                // between two choices its lamp may move, change or go out
                if p.open != Some(false) {
                    match self.pillar_lamp(world, p.idx).filter(|(now, _)| now == id) {
                        Some((_, lamp)) => p.lamp = lamp,
                        None => p.chosen = false,
                    }
                }
                if looks > 0 && p.look_due(view.now, new) {
                    looks -= 1;
                    p.open = Some(sky_over(p.lamp.at, p.lamp.size, |from, far| self.covered_above(world, from, far)));
                    p.looked = Some((p.lamp.at, view.now));
                }
                p.step(view.dt);
            }
            state.pillars.retain(|_, p| p.chosen || p.fade > 0.0);
            state.clock = (state.clock + view.world_dt) % SHIMMER_LOOP;
        }
        out.extend(
            state
                .pillars
                .iter()
                .filter(|(_, p)| p.fade > 0.0)
                .filter_map(|(id, p)| quad(&p.lamp, p.fade * shimmer(id, state.clock), &look, view)),
        );
        self.light_pillars = state;
    }

    /// The lamps within the draw distance that may have a pillar.
    fn pillar_lamps(&self, world: &World, view: &PillarView) -> Vec<(Uuid, usize, Lamp)> {
        self.light_objects
            .iter()
            .filter_map(|&idx| {
                let (id, lamp) = self.pillar_lamp(world, idx)?;
                (lamp.at.distance(view.eye) < view.range).then_some((id, idx, lamp))
            })
            .collect()
    }

    /// The lamp of an object: a light of the world that is drawn and gives
    /// light, as `light_candidates` keeps them, not worn and over the water.
    fn pillar_lamp(&self, world: &World, idx: usize) -> Option<(Uuid, Lamp)> {
        let o = world.objects.get(idx)?;
        let l = o.extra.light?;
        let g = self.gpu.get(idx)?;
        let strength = strength(l.color, l.radius);
        if g.hud
            || !g.is_light
            || strength < WEAKEST
            || !gives_light(l.color, l.radius)
            || !world.parcel_object_visible(idx)
            || self.hidden_types.unloads_object(world, idx)
        {
            return None;
        }
        let root = world.objects.get(world.objects.linkset_root(idx));
        if worn(world, o).is_some() || root.is_some_and(|r| r.is_attachment()) {
            return None;
        }
        if world.water_height_at(g.center).is_some_and(|water| g.center.z < water) {
            return None;
        }
        let color = Vec3::new(l.color[0], l.color[1], l.color[2]).max(Vec3::ZERO);
        let lamp = Lamp {
            at: g.center,
            hue: color / color.max_element().max(1e-4),
            strength,
            size: o.visual_scale().length() * 0.5,
        };
        Some((o.full_id, lamp))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_prim::extra::LightParams;

    const LOOK: PillarLook = PillarLook {
        gain: 1.0,
        rise: 0.325,
        most: 160,
    };

    fn view(eye: Vec3) -> PillarView {
        PillarView {
            eye,
            range: 256.0,
            night: 1.0,
            now: Instant::now(),
            dt: 0.05,
            world_dt: 0.05,
        }
    }

    fn lamp(at: Vec3) -> Lamp {
        Lamp {
            at,
            hue: Vec3::ONE,
            strength: 1.0,
            size: 0.2,
        }
    }

    fn found(lamps: &[Lamp]) -> Vec<(Uuid, usize, Lamp)> {
        lamps
            .iter()
            .enumerate()
            .map(|(i, l)| (Uuid::from_u128(i as u128 + 1), i, *l))
            .collect()
    }

    fn indices(chosen: &[(Uuid, usize, Lamp)]) -> Vec<usize> {
        chosen.iter().map(|c| c.1).collect()
    }

    #[test]
    fn a_street_lamp_has_one_and_a_fairy_light_none() {
        assert!((strength([1.0, 1.0, 1.0, 1.0], 8.0) - 1.0).abs() < 1e-6);
        assert!(strength([1.0, 0.6, 0.2, 0.5], 10.0) > WEAKEST);
        assert!(strength([1.0, 1.0, 1.0, 1.0], 1.0) < WEAKEST);
        assert!(strength([1.0, 1.0, 1.0, 0.0], 20.0) < WEAKEST);
        // the brightest light is no lighthouse
        assert!(strength([1.0; 4], 20.0) <= 1.25);
    }

    #[test]
    fn lamps_close_together_share_the_strongest_ones() {
        let mut lamps = [
            lamp(Vec3::new(20.0, 0.0, 5.0)),
            // a cluster of three bulbs on the same post, one above another
            lamp(Vec3::new(21.0, 0.0, 5.0)),
            lamp(Vec3::new(20.0, 0.5, 9.0)),
            lamp(Vec3::new(40.0, 0.0, 5.0)),
        ];
        lamps[1].strength = 1.2;
        let chosen = choose(found(&lamps), Vec3::ZERO, 10, |_| false);
        assert_eq!(indices(&chosen), [1, 3]);
    }

    #[test]
    fn the_most_are_kept_nearest_first_without_trading_places() {
        let lamps: Vec<Lamp> = (0..20).map(|i| lamp(Vec3::new(20.0 + i as f32 * 5.0, 0.0, 5.0))).collect();
        let chosen = choose(found(&lamps), Vec3::ZERO, 4, |_| false);
        assert_eq!(indices(&chosen), [0, 1, 2, 3]);
        // one step farther along, the last kept holds against a new one as
        // near as it
        let had: Vec<Uuid> = chosen.iter().map(|c| c.0).collect();
        let eye = Vec3::new(29.0, 0.0, 5.0);
        assert_eq!(indices(&choose(found(&lamps), eye, 4, |id| had.contains(id))), [0, 1, 2, 3]);
        // far down the street, they follow
        let eye = Vec3::new(115.0, 0.0, 5.0);
        assert_eq!(indices(&choose(found(&lamps), eye, 4, |id| had.contains(id))), [16, 17, 18, 19]);
        assert!(choose(found(&lamps), Vec3::ZERO, 0, |_| false).is_empty());
    }

    /// A flat cover over `x` and `y` at the height `z`.
    fn slab(x: [f32; 2], y: [f32; 2], z: f32) -> impl Fn(Vec3, f32) -> bool {
        move |from, far| from.x >= x[0] && from.x <= x[1] && from.y >= y[0] && from.y <= y[1] && from.z < z && z - from.z <= far
    }

    #[test]
    fn a_roof_covers_a_lamp_and_its_own_hood_does_not() {
        let at = Vec3::new(0.0, 0.0, 5.0);
        assert!(sky_over(at, 0.2, |_, _| false), "in the open");
        assert!(sky_over(at, 0.2, slab([-0.4, 0.4], [-0.4, 0.4], 5.3)), "a street lamp's hood");
        assert!(!sky_over(at, 0.2, slab([-4.0, 4.0], [-4.0, 4.0], 5.3)), "a ceiling just over it");
        assert!(!sky_over(at, 0.2, slab([-4.0, 4.0], [-4.0, 4.0], 9.0)), "a high ceiling");
        assert!(sky_over(at, 0.2, slab([-90.0, 90.0], [-90.0, 90.0], 900.0)), "a skybox far above");
        // on the front of a house: the roof behind it, the street before it
        assert!(sky_over(at, 0.2, slab([0.3, 9.0], [-9.0, 9.0], 8.0)), "a porch light on a wall");
        assert!(!sky_over(at, 0.2, slab([-0.5, 9.0], [-9.0, 9.0], 8.0)), "under the eaves");
        // a wide sign: its own top is not a roof
        assert!(sky_over(at, 3.0, slab([-2.5, 2.5], [-0.1, 0.1], 7.0)), "a sign lit all over");
    }

    #[test]
    fn the_lamps_under_a_roof_take_nobodys_place() {
        // a hall's two lamps by its door, and the lamp outside, fainter
        let mut lamps = [
            lamp(Vec3::new(20.0, 0.0, 5.0)),
            lamp(Vec3::new(20.0, 6.0, 5.0)),
            lamp(Vec3::new(21.5, 0.0, 5.0)),
        ];
        lamps[2].strength = 0.5;
        let mut state = LightPillars::default();
        let chosen = |s: &LightPillars| {
            let mut all: Vec<usize> = s.pillars.values().filter(|p| p.chosen).map(|p| p.idx).collect();
            all.sort_unstable();
            all
        };
        state.choose(found(&lamps), Vec3::ZERO, 2);
        assert_eq!(chosen(&state), [0, 1]);
        for p in state.pillars.values_mut() {
            p.open = Some(false);
        }
        state.choose(found(&lamps), Vec3::ZERO, 2);
        assert_eq!(chosen(&state), [0, 1, 2], "the one outside, the two still looked at");
        // its roof taken away, a lamp takes its place again
        state.pillars.get_mut(&Uuid::from_u128(1)).unwrap().open = Some(true);
        state.choose(found(&lamps), Vec3::ZERO, 2);
        assert_eq!(chosen(&state), [0, 1]);
    }

    #[test]
    fn a_new_lamps_roof_is_looked_for_before_the_others_again() {
        let now = Instant::now() + ROOF_AGAIN;
        let mut p = Pillar::new(0, lamp(Vec3::ZERO));
        assert!(p.is_new() && p.look_due(now, true));
        p.looked = Some((Vec3::ZERO, now - ROOF_AGAIN));
        assert!(!p.is_new() && p.look_due(now, false));
        assert!(!p.look_due(now, true), "a new one goes first");
        // seen a moment ago, it waits, unless its lamp has moved
        p.looked = Some((Vec3::ZERO, now));
        assert!(!p.look_due(now, false));
        p.lamp.at.x = 2.0 * ROOF_MOVED;
        assert!(p.look_due(now, false));
        // no longer chosen, it is not looked at
        p.chosen = false;
        assert!(!p.look_due(now, false));
        p.looked = None;
        assert!(!p.is_new() && !p.look_due(now, true));
    }

    #[test]
    fn a_pillar_stands_on_its_lamp_as_tall_in_the_view_near_and_far() {
        let v = view(Vec3::new(0.0, 0.0, 2.0));
        let angle = |x: f32| {
            let q = quad(&lamp(Vec3::new(x, 0.0, 5.0)), 1.0, &LOOK, &v).expect("seen");
            let foot = q.pos[2] - q.axis[2] * 0.5;
            assert!((foot - 5.0).abs() < 1e-3, "{x} m: its foot is at {foot}");
            assert_eq!([q.axis[0], q.axis[1]], [0.0, 0.0], "upright");
            assert_eq!([q.pos[0], q.pos[1]], [x, 0.0]);
            (q.axis[2] / x).atan().to_degrees()
        };
        let (near, far) = (angle(60.0), angle(200.0));
        assert!((near - far).abs() < 4.0 && far > 17.0, "{near}° {far}°");
    }

    #[test]
    fn nothing_shows_at_the_lamp_under_it_over_it_or_past_the_draw_distance() {
        let l = lamp(Vec3::new(50.0, 0.0, 5.0));
        let shows = |eye: Vec3| quad(&l, 1.0, &LOOK, &view(eye)).is_some();
        assert!(shows(Vec3::new(20.0, 0.0, 2.0)));
        assert!(!shows(Vec3::new(48.0, 0.0, 4.0)), "beside it");
        assert!(!shows(Vec3::new(50.0, 0.5, 40.0)), "over it");
        assert!(!shows(Vec3::new(50.0, 0.5, -30.0)), "under it");
        assert!(!shows(Vec3::new(-207.0, 0.0, 5.0)), "past the draw distance");
        assert!(!shows(l.at), "in it");
        // and not by day, whatever the lamp
        let day = PillarView {
            night: 0.0,
            ..view(Vec3::new(20.0, 0.0, 2.0))
        };
        assert!(quad(&l, 1.0, &LOOK, &day).is_none());
    }

    #[test]
    fn the_shimmer_is_slight_and_its_clock_starts_again_unseen() {
        for id in [1u128, 77, 4095, u128::MAX].map(Uuid::from_u128) {
            for t in 0..200 {
                let s = shimmer(&id, t as f32 * 0.31);
                assert!((0.8..1.2).contains(&s), "{s}");
            }
            assert!((shimmer(&id, 0.0) - shimmer(&id, SHIMMER_LOOP)).abs() < 1e-3);
        }
    }

    /// The scene of two prims, the first a lamp.
    fn lit_scene() -> (World, Scene, usize) {
        let (mut world, mut scene, prim, _) = crate::scene::picking::tests::scene_with_two_objects();
        world.objects.get_mut_untracked(prim).unwrap().extra.light = Some(LightParams {
            color: [1.0, 0.8, 0.5, 1.0],
            radius: 10.0,
            cutoff: 0.0,
            falloff: 0.75,
        });
        let center = world.objects.get(prim).unwrap().position;
        scene.light_objects.insert(prim);
        (scene.gpu[prim].is_light, scene.gpu[prim].center) = (true, center);
        (world, scene, prim)
    }

    #[test]
    fn only_a_light_of_the_world_that_is_drawn_has_one() {
        let (mut world, mut scene, prim) = lit_scene();
        let has = |scene: &Scene, world: &World| scene.pillar_lamp(world, prim).is_some();
        let (id, l) = scene.pillar_lamp(&world, prim).expect("a lamp");
        assert_eq!(id, world.objects.get(prim).unwrap().full_id);
        assert_eq!((l.at, l.hue.x), (scene.gpu[prim].center, 1.0));
        // a face of a HUD lights nothing in the world
        scene.gpu[prim].hud = true;
        assert!(!has(&scene, &world));
        scene.gpu[prim].hud = false;
        // worn by an avatar: a face light
        let wearer = world
            .objects
            .slots
            .iter()
            .flatten()
            .find(|o| o.is_avatar())
            .map(|o| o.key.local_id)
            .expect("an avatar of the demo");
        world.objects.get_mut(prim).unwrap().parent_id = wearer;
        assert!(!has(&scene, &world), "worn");
        world.objects.get_mut(prim).unwrap().parent_id = 0;
        assert!(has(&scene, &world));
        // a glowing face without a light
        world.objects.get_mut_untracked(prim).unwrap().extra.light = None;
        assert!(!has(&scene, &world));
    }

    #[test]
    fn a_pillar_comes_in_holds_through_a_photo_and_goes_with_its_lamp() {
        let (mut world, mut scene, prim) = lit_scene();
        let at = scene.gpu[prim].center;
        let mut v = view(at + Vec3::new(-30.0, 0.0, -2.0));
        let mut draw = |world: &World, scene: &mut Scene, look: Option<PillarLook>, dt: f32| {
            v.now += Duration::from_secs_f32(dt);
            (v.dt, v.world_dt) = (dt, dt);
            let mut out = Vec::new();
            scene.draw_light_pillars(world, look, &v, &mut out);
            out.first().map(|q| q.glow)
        };
        let first = draw(&world, &mut scene, Some(LOOK), 0.05).expect("it comes in at once");
        let mut last = first;
        for _ in 0..60 {
            last = draw(&world, &mut scene, Some(LOOK), 0.05).expect("there");
        }
        assert!(last > first + 0.03, "it fades in: {first} then {last}");
        // the later parts of a photo show the same
        for _ in 0..3 {
            assert_eq!(draw(&world, &mut scene, Some(LOOK), 0.0), Some(last));
        }
        // the lamp goes out: it fades, then nothing is kept of it
        world.objects.get_mut_untracked(prim).unwrap().extra.light = None;
        assert!(draw(&world, &mut scene, Some(LOOK), 0.05).is_some_and(|glow| glow < last + 0.02));
        for _ in 0..40 {
            draw(&world, &mut scene, Some(LOOK), 0.05);
        }
        assert_eq!(draw(&world, &mut scene, Some(LOOK), 0.05), None);
        assert!(scene.light_pillars.pillars.is_empty());
        // off: nothing drawn, nothing kept
        assert_eq!(draw(&world, &mut scene, None, 0.05), None);
        assert!(scene.light_pillars.chosen_at.is_none());
    }
}
