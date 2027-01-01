//! Aurora Weather's light pillars (weather/pillars.rs; Aurora's own): a
//! tall, faint beam upright over each lamp around, at night.
//!
//! The lamps are the world's real lights, point lights and projectors: a
//! face that only glows or is full bright has none, and neither has a light
//! worn by an avatar (each face light of a crowd would raise a beam). They
//! are chosen apart from the frame's light list (`lights.rs`), four times a
//! second: that list keeps the lights that reach the view, and a lamp just
//! under the screen's edge, or too far to light anything seen, still has its
//! pillar in sight. Lamps close together share the strongest one's.
//!
//! The light goes out sideways to them, and a little up: a lamp under a roof
//! has none, nor has one shut in by solid walls ([`covered`],
//! `Scene::meets`). A street lamp's own small cap is no roof, the glass of a
//! lantern lets the light out, and its bulb shuts nothing in: a light often
//! sits inside the part that shines. A few lamps are looked at a frame, and what
//! was seen is remembered; a covered one takes nobody's place, and is only
//! looked at again now and then.
//!
//! In nature a pillar is no beam standing over the lamp: crystals all along
//! the way mirror it, each at the height where its tilt sends the light to
//! the eye. So it is upright from wherever it is seen, and its height is an
//! angle: drawn over the lamp, it is made as tall as that angle asks at the
//! lamp's distance. A lamp close by has none, with hardly a crystal on the way
//! to it (`NONE_WITHIN`), nor is there any to see from under one or over it.
//!
//! Not all start at their lamp: the crystals that mirror it float halfway
//! between it and the eye, lower here and higher there, so that some pillars
//! hang clear over theirs, each at its own height, and rise or sink as one
//! walks ([`aloft`]).
//!
//! Each is one quad of the particle pass (`particle_flags::PILLAR`), hidden
//! by what stands in front; nothing is made or run while they are off.

use super::lights::{gives_light, worn};
use super::picking::{FacePick, ray_may_hit};
use super::{Pass, Scene};
use crate::weather::pillars::PillarLook;
use crate::world::World;
use aurora_render::{DrawRecord, ParticleInstance, flags, particle_flags};
use glam::{Vec2, Vec3};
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
/// The lamps whose cover is looked for in one frame, at most.
const COVER_TESTS: usize = 3;
/// A cover is looked for again after this long, or once the lamp has moved
/// this far (m): doors open, houses are rezzed, boats sail under bridges.
const COVER_AGAIN: Duration = Duration::from_secs(10);
const COVER_MOVED: f32 = 0.5;
/// Sooner the first times (`COVER_FIRST` of them): a lantern's cap, or the
/// house, may load after the light in it.
const COVER_SOON: Duration = Duration::from_secs(2);
const COVER_FIRST: u8 = 6;
/// How far up a roof covers a lamp (m).
const COVER_REACH: f32 = 40.0;
/// How far over a lamp its own cap may be (m), which is no roof: any higher
/// it is one, or when it goes on this far beside the lamp (`covered`).
const CAP: f32 = 1.5;
const CAP_WIDE: f32 = 1.2;
/// A lamp under a cap is shut in when this many of the rays sent around it
/// meet something solid. The corner of two walls behind it, or a few bars,
/// are not enough.
const AROUND: usize = 8;
const AROUND_MOST: usize = 7;
/// The rays sent up from a lamp, its middle first, and how many must meet
/// something: a chain it hangs from, the wall beside it or the point where
/// the slopes of a cap meet, which one ray may slip through, do not decide.
const COVER_RAYS: [Vec3; 5] = [Vec3::ZERO, Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y];
const COVER_MOST: usize = 3;
/// How far past a face that does not count a ray goes on (m).
const COVER_PAST: f32 = 0.002;
/// A lamp this near the eye has no pillar (m), and one from there on more and
/// more of it, all of it this far.
const NONE_WITHIN: f32 = 12.0;
const FULL_FROM: f32 = 45.0;
/// The highest a pillar hangs over its lamp, in its own lengths, at the
/// Variation slider's middle.
const ALOFT: f32 = 0.6;
/// How far apart the crystals are lower and higher (m), and after how many
/// such steps it starts again: 256 m in all, for the world's coordinates to
/// move by a region without a jump.
const PATCH: f32 = 32.0;
const PATCHES: i32 = 8;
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
    /// It goes on while the world is frozen for a photo: the camera flies on
    /// to other lamps.
    pub now: Instant,
    /// Seconds since the last frame: 0 in the later parts of one photo, and
    /// all through a 360° one, which must show what the first did.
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
    /// Its own share of how high its pillar hangs (0..1).
    own: f32,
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
    /// Nothing is over it: None until looked at.
    open: Option<bool>,
    /// Where it was and when, the last time a cover was looked for.
    looked: Option<(Vec3, Instant)>,
    /// How many times it was, up to `COVER_FIRST`.
    times: u8,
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
            times: 0,
            fade: 0.0,
        }
    }

    /// Whether a cover is to be looked for (again).
    fn look_due(&self, now: Instant) -> bool {
        let Some((at, when)) = self.looked else {
            return self.chosen;
        };
        let again = if self.times < COVER_FIRST { COVER_SOON } else { COVER_AGAIN };
        self.chosen && (now.saturating_duration_since(when) >= again || at.distance(self.lamp.at) > COVER_MOVED)
    }

    /// What was seen over it at `now`.
    fn seen(&mut self, covered: bool, now: Instant) {
        self.open = Some(!covered);
        self.looked = Some((self.lamp.at, now));
        self.times = self.times.saturating_add(1).min(COVER_FIRST);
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

    /// The lamps whose cover is looked for in this frame: those never looked
    /// at first, then those that have waited the longest. A mall's hundreds,
    /// or a few on the move, keep nobody else waiting.
    fn due(&self, now: Instant) -> Vec<Uuid> {
        let due = self.pillars.iter().filter(|(_, p)| p.look_due(now));
        let mut due: Vec<(Option<Instant>, Uuid)> = due.map(|(id, p)| (p.looked.map(|(_, when)| when), *id)).collect();
        due.sort_unstable();
        due.into_iter().take(COVER_TESTS).map(|(_, id)| id).collect()
    }

    /// The lamps found around become those that have a pillar: the ones
    /// kept go on as they are, the new ones come in, the others fade. Those
    /// known to be covered stay too, beside the others: a mall's lamps
    /// neither fill the count nor hide the one at its door.
    fn choose(&mut self, found: Vec<(Uuid, usize, Lamp)>, eye: Vec3, most: usize) {
        let covered = |id: &Uuid| self.pillars.get(id).is_some_and(|p| p.open == Some(false));
        let (under, found): (Vec<_>, Vec<_>) = found.into_iter().partition(|(id, ..)| covered(id));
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

/// How much of its pillar a lamp has (0..1), `to` it from the eye: none close
/// by, nor from under or over it.
fn shown(to: Vec3) -> f32 {
    let dist = to.length();
    let level = 1.0 - smoothstep(0.55, 0.9, to.z.abs() / dist.max(1e-3));
    smoothstep(NONE_WITHIN, FULL_FROM, dist) * level
}

/// The lamps that have a pillar, `most` of them: those that show the most
/// first, strong and near but not close by, those `kept` from the last time a
/// little ahead, each taking in the lamps around it (`SHARED`). One that
/// shows none from here takes nobody's place.
fn choose(mut found: Vec<(Uuid, usize, Lamp)>, eye: Vec3, most: usize, kept: impl Fn(&Uuid) -> bool) -> Vec<(Uuid, usize, Lamp)> {
    let weight = |(id, _, lamp): &(Uuid, usize, Lamp)| {
        let to = lamp.at - eye;
        lamp.strength * shown(to) / (1.0 + to.length() / 80.0) * if kept(id) { KEPT } else { 1.0 }
    };
    // (each weight once: the lamps of a busy region are hundreds)
    let weights = found.iter().enumerate().map(|(i, l)| (weight(l), i));
    let mut order: Vec<(f32, usize)> = weights.filter(|(weight, _)| *weight > 0.0).collect();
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

/// Whether most of the rays sent up from a lamp, a few centimetres apart,
/// meet something. `meets`: from this far beside its middle.
fn most(size: f32, mut meets: impl FnMut(Vec3) -> bool) -> bool {
    let out = (size * 0.5).clamp(0.02, 0.12);
    let (mut met, mut left) = (0, COVER_RAYS.len());
    for side in COVER_RAYS {
        met += usize::from(meets(side * out));
        left -= 1;
        if met >= COVER_MOST || met + left < COVER_MOST {
            break;
        }
    }
    met >= COVER_MOST
}

/// Whether a lamp at `at` is covered, its prim `size` from its centre to a
/// corner: under a roof, or shut in. `over`: whether something, glass too, is
/// straight above a point, this near. `wall`: whether something solid stands
/// beside the lamp, in a direction and this near.
fn covered(at: Vec3, size: f32, over: impl Fn(Vec3, f32) -> bool, wall: impl Fn(Vec3, f32) -> bool) -> bool {
    // a roof, looked for from over any cap
    let high = CAP.max(size + 0.1).min(10.0);
    if most(size, |out| over(at + out + Vec3::Z * high, COVER_REACH - high)) {
        return true;
    }
    if !most(size, |out| over(at + out, high)) {
        return false;
    }
    // a ceiling just over it: it goes on over two sides next to each other,
    // or over one and no more than one other is open. A side where a wall
    // stands is neither: what is over the far side of it is not over the lamp.
    let wide = CAP_WIDE.max(size + 0.2).min(4.0);
    let sides = [Vec3::X, Vec3::Y, Vec3::NEG_X, Vec3::NEG_Y].map(|side| (!wall(side, wide)).then(|| over(at + side * wide, high)));
    let open = sides.iter().filter(|side| **side == Some(false)).count();
    let roofed = |k: usize| sides[k % sides.len()] == Some(true);
    if (0..sides.len()).any(|k| roofed(k) && (open < 2 || roofed(k + 1))) {
        return true;
    }
    // or solid walls around the light: as near as those told apart above, and
    // as far as the corners they make
    let near = wide * std::f32::consts::SQRT_2;
    let open = (0..AROUND).filter(|k| {
        let turn = 0.2 + *k as f32 * std::f32::consts::TAU / AROUND as f32;
        !wall(Vec3::new(turn.cos(), turn.sin(), 0.0), near)
    });
    open.take(AROUND - AROUND_MOST + 1).count() <= AROUND - AROUND_MOST
}

/// How a face shines, from what it is drawn with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Shine {
    /// Full bright, or it glows.
    bright: bool,
    /// Its glTF material gives light.
    emissive: bool,
}

impl Shine {
    pub fn of(record: &DrawRecord) -> Shine {
        let [r, g, b, glow] = record.emissive;
        Shine {
            bright: record.flags[0] & flags::FULLBRIGHT != 0 || glow > 0.0,
            emissive: r.max(g).max(b) > 0.01,
        }
    }

    /// Whether such a face of a lamp is the part that shines, met from
    /// `inside` or not. An emissive `map` may light the glass and leave the
    /// cap dark, on one face: only the part the light is in counts then.
    fn is_bulb(self, map: bool, inside: bool) -> bool {
        self.bright || self.emissive && (inside || !map)
    }
}

/// How a lamp's pillar wavers (about 1): slowly, each in its own time, as
/// the crystals drift through it. `clock` in seconds, under `SHIMMER_LOOP`.
fn shimmer(id: &Uuid, clock: f32) -> f32 {
    let own = (id.as_u128() % 4096) as f32 / 4096.0 * std::f32::consts::TAU;
    1.0 + 0.09 * (clock * 0.7 + own).sin() + 0.05 * (clock * 1.9 + own * 3.0).sin()
}

/// A number of 0..1 for `n`, unlike those of its neighbours.
fn scatter(n: u64) -> f32 {
    let mixed = (n ^ (n >> 31)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    ((mixed ^ (mixed >> 29)).wrapping_mul(0xBF58_476D_1CE4_E5B9) >> 40) as f32 / (1u64 << 24) as f32
}

/// How low or high the crystals float at `at` (0..1), even from one place to
/// the next.
fn crystals(at: Vec2) -> f32 {
    let (cell, part) = ((at / PATCH).floor(), (at / PATCH).fract_gl());
    let part = part * part * (Vec2::splat(3.0) - 2.0 * part);
    let corner = |x: i32, y: i32| {
        let wrap = |v: f32, by: i32| (v as i32).wrapping_add(by).rem_euclid(PATCHES) as u64;
        scatter(1 + wrap(cell.x, x) * PATCHES as u64 + wrap(cell.y, y))
    };
    let along = |y: i32| corner(0, y) + (corner(1, y) - corner(0, y)) * part.x;
    along(0) + (along(1) - along(0)) * part.y
}

/// How high over its lamp a pillar hangs, in its own lengths: by the lamp, and
/// by the crystals halfway to `eye`. A few stand on their lamp.
fn aloft(lamp: &Lamp, eye: Vec3) -> f32 {
    let here = crystals((lamp.at.truncate() + eye.truncate()) * 0.5);
    let high = (0.6 * lamp.own + 0.4 * here - 0.3) / 0.7;
    ALOFT * high.clamp(0.0, 1.0).powf(1.2)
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
    // it goes with the lamp, at the end of the draw distance
    let far = 1.0 - smoothstep(0.85, 1.0, dist / view.range.max(1.0));
    // the higher it hangs, the fainter
    let aloft = aloft(lamp, view.eye) * look.vary;
    let light = PEAK * look.gain * view.night * lamp.strength * lit * shown(to) * far * (1.0 - 0.5 * aloft);
    if !light.is_finite() || light < 0.002 {
        return None;
    }
    // (a few metres more, for a near lamp's not to be a stub)
    let height = look.rise * (flat + 12.0) * (1.0 + aloft);
    // (it keeps its length, further up)
    let start = aloft / (1.0 + aloft);
    // about as wide as its lamp with the halo around it, and a degree more:
    // some wider, some narrower
    let width = (0.15 + lamp.size.min(0.4) * 0.8 + 0.016 * flat) * (0.7 + 0.8 * (lamp.own * 7.0).fract()).powf(look.vary);
    // the crystals whiten the light a little
    let hue = lamp.hue.lerp(Vec3::ONE, 0.15);
    let rgb = hue
        .to_array()
        .map(|c| (crate::build::ui::common::linear_to_srgb(c).clamp(0.0, 1.0) * 255.0).round() as u8);
    Some(ParticleInstance {
        pos: (lamp.at + Vec3::Z * (height * 0.5)).to_array(),
        texture: 0,
        size: [width, height],
        flags: particle_flags::EMISSIVE
            | particle_flags::ADDITIVE
            | particle_flags::AXIS
            | particle_flags::PILLAR
            | particle_flags::BRIGHTNESS,
        color: [rgb[0], rgb[1], rgb[2], (start * 255.0).round() as u8],
        axis: [0.0, 0.0, height],
        // PART_BRIGHTNESS: the shader multiplies colour by max(1 + 2 * glow, 0),
        // so light maps straight onto brightness, with no bloom and no steps
        glow: (light - 1.0) * 0.5,
        ..Default::default()
    })
}

impl Scene {
    /// The light pillars of this frame, added to its particles. `shine`: how
    /// the face of a draw record shines.
    pub fn draw_light_pillars(
        &mut self,
        world: &World,
        look: Option<PillarLook>,
        view: &PillarView,
        shine: &dyn Fn(u32) -> Shine,
        out: &mut Vec<ParticleInstance>,
    ) {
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
            for (id, p) in &mut state.pillars {
                // between two choices its lamp may move, change or go out
                if p.chosen && p.open != Some(false) {
                    match self.pillar_lamp(world, p.idx).filter(|(now, _)| now == id) {
                        Some((_, lamp)) => p.lamp = lamp,
                        None => p.chosen = false,
                    }
                }
            }
            for id in state.due(view.now) {
                let Some(p) = state.pillars.get_mut(&id) else {
                    continue;
                };
                let (idx, at) = (p.idx, p.lamp.at);
                let over = |from: Vec3, far: f32| self.meets(world, idx, (from, Vec3::Z), far, false, shine);
                let wall = |along: Vec3, far: f32| self.meets(world, idx, (at, along), far, true, shine);
                let covered = covered(at, p.lamp.size, over, wall);
                p.seen(covered, view.now);
            }
            for p in state.pillars.values_mut() {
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

    /// Whether a ray sent from the light of the object `lamp` meets something
    /// within `far` m: a face that is drawn, whichever side is seen, or only
    /// a `solid` one, which no light goes through (not blended, nor cut out).
    /// What does not count: avatars and what they wear, and of the lamp
    /// itself the faces that shine (its bulb, a lit glass) and, for a plain
    /// prim, the shape the light is in.
    fn meets(&self, world: &World, lamp: usize, ray: (Vec3, Vec3), far: f32, solid: bool, shine: &dyn Fn(u32) -> Shine) -> bool {
        let mut near = Vec::new();
        self.pick.ray_candidates(ray, &mut near);
        let root = world.objects.linkset_root(lamp);
        let now = Instant::now();
        near.iter().any(|&idx| {
            let (Some(g), Some(o)) = (self.gpu.get(idx), world.objects.get(idx)) else {
                return false;
            };
            if g.hud
                || g.rigged
                || g.hidden
                || g.owner_avatar.is_some()
                || o.pcode != aurora_prim::params::LL_PCODE_VOLUME
                || !ray_may_hit(g, ray)
            {
                return false;
            }
            let own = world.objects.linkset_root(idx) == root;
            let holds = idx == lamp && !o.visual_volume().is_mesh();
            let mut gone = 0.0;
            // (each turn goes on past a face, to the last one within `far`)
            loop {
                let on = (ray.0 + ray.1 * gone, ray.1);
                let Some(hit) = self
                    .face_hit_mode(world, idx, on, now, true, FacePick::Geometry)
                    .filter(|hit| hit.t.is_finite() && gone + hit.t <= far)
                else {
                    return false;
                };
                let inside = hit.normal.dot(ray.1) > 0.0;
                // (a face without a record, or never drawn, is invisible; so
                // is one whose colour is, unless a glTF material replaces it)
                let face = g.faces.iter().find(|f| usize::from(f.te_index) == hit.face);
                let counts = face.is_some_and(|f| {
                    f.pass != Pass::Hidden
                        && (f.pbr_alpha.is_some() || f.te_alpha >= 0.004)
                        && !(holds && inside)
                        && !(own && shine(f.record).is_bulb(!f.aux_tex[2].is_nil(), inside))
                        && (!solid || self.solid_face(g, hit.face))
                });
                if counts {
                    return true;
                }
                gone += hit.t.max(0.0) + COVER_PAST;
            }
        })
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
            own: scatter(o.full_id.as_u128() as u64 ^ (o.full_id.as_u128() >> 64) as u64),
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
        vary: 1.0,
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
            own: 0.0,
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
        let lamps: Vec<Lamp> = (0..20).map(|i| lamp(Vec3::new(60.0 + i as f32 * 5.0, 0.0, 5.0))).collect();
        let chosen = choose(found(&lamps), Vec3::ZERO, 4, |_| false);
        assert_eq!(indices(&chosen), [0, 1, 2, 3]);
        // far down the street, they follow
        let had: Vec<Uuid> = chosen.iter().map(|c| c.0).collect();
        let eye = Vec3::new(210.0, 0.0, 5.0);
        assert_eq!(indices(&choose(found(&lamps), eye, 4, |id| had.contains(id))), [16, 17, 18, 19]);
        assert!(choose(found(&lamps), Vec3::ZERO, 0, |_| false).is_empty());
        // of two alike, the one that has its pillar keeps it
        let two = [lamp(Vec3::new(60.0, 0.0, 5.0)), lamp(Vec3::new(-63.0, 0.0, 5.0))];
        assert_eq!(indices(&choose(found(&two), Vec3::ZERO, 1, |_| false)), [0]);
        assert_eq!(indices(&choose(found(&two), Vec3::ZERO, 1, |id| *id == Uuid::from_u128(2))), [1]);
    }

    #[test]
    fn the_lamps_close_by_take_nobodys_place() {
        // a square of lanterns around, more than the most, and one far off
        let mut lamps: Vec<Lamp> = (0..48u8)
            .map(|i| lamp(Vec3::new(f32::from(i % 7) * 2.2 - 6.6, f32::from(i / 7) * 2.2 - 6.6, 5.0)))
            .collect();
        lamps.push(lamp(Vec3::new(60.0, 0.0, 5.0)));
        let eye = Vec3::new(0.0, 0.0, 3.0);
        assert_eq!(indices(&choose(found(&lamps), eye, 48, |_| false)), [48]);
        // nor do those of a skybox overhead
        let mut lamps: Vec<Lamp> = (0..48u8)
            .map(|i| lamp(Vec3::new(f32::from(i % 7) * 2.2 - 6.6, f32::from(i / 7) * 2.2 - 6.6, 48.0)))
            .collect();
        lamps.push(lamp(Vec3::new(20.0, 0.0, 3.0)));
        assert_eq!(indices(&choose(found(&lamps), eye, 48, |_| false)), [48]);
        // nor does one that shows next to nothing come before it
        let two = [lamp(Vec3::new(14.0, 0.0, 5.0)), lamp(Vec3::new(60.0, 0.0, 5.0))];
        assert_eq!(indices(&choose(found(&two), eye, 1, |_| false)), [1]);
    }

    /// A box from `min` to `max`, seen from a lamp at the origin.
    type Block = ([f32; 3], [f32; 3]);

    /// Whether a lamp at the origin is covered by these solid blocks and
    /// these ones of glass.
    fn shut(solid: &[Block], glass: &[Block]) -> bool {
        let meets = |blocks: &[Block], from: Vec3, along: Vec3, far: f32| {
            let hit = |(min, max): &Block| super::super::picking::ray_box(from, along, Vec3::from(*min), Vec3::from(*max));
            blocks.iter().filter_map(hit).any(|t| t <= far)
        };
        covered(
            Vec3::ZERO,
            0.2,
            |from, far| meets(solid, from, Vec3::Z, far) || meets(glass, from, Vec3::Z, far),
            |along, far| meets(solid, Vec3::ZERO, along, far),
        )
    }

    const SMALL_CAP: Block = ([-0.4, -0.4, 0.3], [0.4, 0.4, 0.35]);

    /// The four panes of a lantern under `SMALL_CAP`.
    fn panes() -> [Block; 4] {
        [
            ([-0.35, -0.35, -0.3], [-0.33, 0.35, 0.3]),
            ([0.33, -0.35, -0.3], [0.35, 0.35, 0.3]),
            ([-0.35, -0.35, -0.3], [0.35, -0.33, 0.3]),
            ([-0.35, 0.33, -0.3], [0.35, 0.35, 0.3]),
        ]
    }

    #[test]
    fn a_roof_covers_a_lamp_and_its_own_small_cap_does_not() {
        let is = |walls: &[Block]| shut(walls, &[]);
        assert!(!is(&[]), "in the open");
        assert!(!is(&[SMALL_CAP]), "a street lamp's cap");
        // a hat, its slopes all around but over the light
        assert!(!is(&[([-0.5, -0.5, 0.05], [0.5, 0.5, 0.3])]), "a deep cap over the light");
        assert!(is(&[([-4.0, -4.0, 0.3], [4.0, 4.0, 0.4])]), "a ceiling just over it");
        assert!(is(&[([-4.0, -4.0, 4.0], [4.0, 4.0, 4.1])]), "a high ceiling");
        assert!(shut(&[], &[([-4.0, -4.0, 4.0], [4.0, 4.0, 4.1])]), "a glass roof");
        assert!(is(&[SMALL_CAP, ([-4.0, -4.0, 4.0], [4.0, 4.0, 4.1])]), "its cap and a roof");
        assert!(!is(&[([-90.0, -90.0, 900.0], [90.0, 90.0, 901.0])]), "a skybox far above");
        // on the front of a house: the wall behind it, the street before it
        let wall = ([0.15, -9.0, -3.0], [9.0, 9.0, 3.0]);
        assert!(!is(&[wall]), "a porch light");
        assert!(!is(&[wall, SMALL_CAP]), "and its cap");
        let other = ([-9.0, 0.15, -3.0], [9.0, 9.0, 3.0]);
        assert!(!is(&[wall, other, SMALL_CAP]), "in a corner, with its cap");
        assert!(is(&[wall, ([-0.5, -9.0, 1.0], [9.0, 9.0, 1.2])]), "under the eaves");
        // by the corner of a low roof, and in the corner of a low room
        assert!(is(&[([-4.0, -4.0, 0.3], [0.2, 0.2, 0.4])]), "a roof's corner");
        let room = [
            ([0.3, -4.0, -2.0], [0.4, 0.4, 1.0]),
            ([-4.0, 0.3, -2.0], [0.4, 0.4, 1.0]),
            ([-4.0, -4.0, 1.0], [0.4, 0.4, 1.1]),
        ];
        assert!(is(&room), "a room's corner");
        // a closet, its walls between what is near and what is far
        let closet = [
            ([1.1, -4.0, -2.0], [1.2, 4.0, 1.0]),
            ([-1.2, -4.0, -2.0], [-1.1, 4.0, 1.0]),
            ([-4.0, 1.1, -2.0], [4.0, 1.2, 1.0]),
            ([-4.0, -1.2, -2.0], [4.0, -1.1, 1.0]),
            ([-4.0, -4.0, 1.0], [4.0, 4.0, 1.1]),
        ];
        assert!(is(&closet), "a closet");
        assert!(!is(&[([-3.0, -0.06, 0.3], [3.0, 0.06, 0.4])]), "the beam it hangs from");
        // a tree beside a street lamp, over two of its sides and not over it
        assert!(!is(&[SMALL_CAP, ([0.5, -4.0, 6.0], [6.0, 6.0, 9.0])]), "beside a tree");
        // a chain it hangs from, up to a beam
        assert!(!is(&[([-0.01, -0.01, 0.2], [0.01, 0.01, 30.0])]), "on a chain");
    }

    #[test]
    fn solid_walls_shut_a_lamp_in_and_a_lanterns_glass_does_not() {
        assert!(shut(&[&panes()[..], &[SMALL_CAP]].concat(), &[]), "shut in a box");
        assert!(!shut(&panes(), &[]), "open at the top");
        assert!(!shut(&[&panes()[1..], &[SMALL_CAP]].concat(), &[]), "one side open");
        assert!(!shut(&[SMALL_CAP], &panes()), "a lantern");
        assert!(!shut(&[], &[&panes()[..], &[SMALL_CAP]].concat()), "one all of glass");
        // the bars of a cage leave it open
        let bars = [(-1.0, -1.0), (-1.0, 1.0), (1.0, -1.0), (1.0, 1.0)]
            .map(|(x, y): (f32, f32)| ([x * 0.36 - 0.03, y * 0.36 - 0.03, -0.3], [x * 0.36 + 0.03, y * 0.36 + 0.03, 0.3]));
        assert!(!shut(&[&bars[..], &[SMALL_CAP]].concat(), &panes()), "with bars and glass");
        // a lantern in a room is under its ceiling
        assert!(shut(&[SMALL_CAP, ([-4.0, -4.0, 2.0], [4.0, 4.0, 2.1])], &panes()), "in a room");
    }

    #[test]
    fn a_face_shines_by_its_light_its_glow_or_its_material() {
        let record = |fl: u32, emissive: [f32; 4]| DrawRecord {
            flags: [fl, 0, 0, 0],
            emissive,
            ..Default::default()
        };
        let plain = Shine::of(&record(0, [0.0; 4]));
        assert_eq!(plain, Shine::default());
        assert!(!plain.is_bulb(false, true));
        for bright in [record(flags::FULLBRIGHT, [0.0; 4]), record(0, [0.0, 0.0, 0.0, 0.1])] {
            assert!(Shine::of(&bright).is_bulb(false, false));
        }
        let emissive = Shine::of(&record(flags::PBR, [1.0, 0.8, 0.5, 0.0]));
        assert!(emissive.is_bulb(false, false), "all of it gives light");
        assert!(!emissive.is_bulb(true, false), "the cap, on the bulb's map");
        assert!(emissive.is_bulb(true, true), "the bulb the light is in");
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
    fn a_lamp_is_looked_at_again_soon_at_first_then_now_and_then() {
        let start = Instant::now();
        let mut p = Pillar::new(0, lamp(Vec3::ZERO));
        assert!(p.look_due(start), "never looked at");
        p.seen(true, start);
        assert_eq!(p.open, Some(false));
        // seen a moment ago, it waits; its cap may still load, not for long
        assert!(!p.look_due(start) && p.look_due(start + COVER_SOON));
        for _ in 0..COVER_FIRST {
            p.seen(false, start);
        }
        assert_eq!(p.open, Some(true));
        assert!(!p.look_due(start + COVER_SOON) && p.look_due(start + COVER_AGAIN));
        // or once its lamp has moved
        p.lamp.at.x = 2.0 * COVER_MOVED;
        assert!(p.look_due(start));
        // no longer chosen, it is not looked at
        p.chosen = false;
        assert!(!p.look_due(start));
        p.looked = None;
        assert!(!p.look_due(start));
    }

    #[test]
    fn no_lamp_waits_for_its_look_behind_new_ones_or_moving_ones() {
        let start = Instant::now();
        let mut state = LightPillars::default();
        for i in 0..8u128 {
            let mut p = Pillar::new(0, lamp(Vec3::ZERO));
            // the first four on the move, looked at just now; the others long ago
            let ago = if i < 4 { Duration::ZERO } else { Duration::from_secs(i as u64) };
            p.seen(false, start + COVER_AGAIN - ago);
            p.lamp.at.x = if i < 4 { 9.0 } else { 0.0 };
            state.pillars.insert(Uuid::from_u128(i), p);
        }
        let ids = |ids: [u128; COVER_TESTS]| ids.map(Uuid::from_u128).to_vec();
        assert_eq!(state.due(start + COVER_AGAIN), ids([7, 6, 5]), "the longest ago first");
        // one never looked at comes before them all
        state.pillars.insert(Uuid::from_u128(20), Pillar::new(0, lamp(Vec3::ZERO)));
        assert_eq!(state.due(start + COVER_AGAIN), ids([20, 7, 6]));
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
            assert_eq!(q.flags & particle_flags::BRIGHTNESS, particle_flags::BRIGHTNESS);
            (q.axis[2] / x).atan().to_degrees()
        };
        let (near, far) = (angle(60.0), angle(200.0));
        assert!((near - far).abs() < 4.0 && far > 17.0, "{near}° {far}°");
    }

    /// A lamp at `x` with this share of its own, and where its pillar starts
    /// and ends in the view from `eye`: degrees over the lamp.
    fn hangs(x: f32, own: f32, eye: Vec3) -> (f32, f32) {
        let l = Lamp {
            own,
            ..lamp(Vec3::new(x, 0.0, 5.0))
        };
        let q = quad(&l, 1.0, &LOOK, &view(eye)).expect("seen");
        let far = (x - eye.x).abs();
        let degrees = |up: f32| (up / far).atan().to_degrees();
        (degrees(f32::from(q.color[3]) / 255.0 * q.axis[2]), degrees(q.axis[2]))
    }

    #[test]
    fn some_pillars_stand_on_their_lamp_and_others_hang_over_it() {
        let eye = Vec3::new(0.0, 0.0, 2.0);
        for x in [20.0, 60.0, 200.0] {
            let (low, high) = (hangs(x, 0.0, eye), hangs(x, 1.0, eye));
            assert!(low.0 < 2.0, "{x} m: {low:?}");
            assert!(high.0 > 4.0 && high.0 < 20.0, "{x} m: {high:?}");
            // and the higher one ends higher: it is not cut short
            assert!(high.1 > low.1 + 3.0, "{x} m: {low:?} {high:?}");
        }
        // the lamps of a street are not all alike
        let own: Vec<f32> = (0..64).map(scatter).collect();
        assert!(own.iter().all(|v| (0.0..1.0).contains(v)));
        assert!(own.iter().filter(|v| **v < 0.3).count() > 8 && own.iter().filter(|v| **v > 0.7).count() > 8);
    }

    #[test]
    fn the_variation_makes_them_all_alike_or_more_unlike() {
        // where one starts on its height, and its width
        let drawn = |own: f32, vary: f32| {
            let l = Lamp {
                own,
                ..lamp(Vec3::new(60.0, 0.0, 5.0))
            };
            let q = quad(&l, 1.0, &PillarLook { vary, ..LOOK }, &view(Vec3::new(0.0, 0.0, 2.0))).expect("seen");
            (q.color[3], q.size[0])
        };
        // (one narrow lamp's own, one wide)
        let (narrow, wide) = (0.86, 0.99);
        assert_eq!(drawn(narrow, 0.0), drawn(wide, 0.0), "all alike");
        assert_eq!(drawn(wide, 0.0).0, 0, "on their lamp");
        let apart = |vary: f32| drawn(wide, vary).1 / drawn(narrow, vary).1;
        assert!(apart(1.0) > 1.5 && apart(2.0) > apart(1.0));
        assert!(drawn(wide, 1.0).0 > 0 && drawn(wide, 2.0).0 > drawn(wide, 1.0).0);
    }

    #[test]
    fn a_pillar_rises_and_sinks_evenly_as_one_walks_and_across_a_region() {
        let from = |x: f32, own: f32| {
            let l = Lamp {
                own,
                ..lamp(Vec3::new(300.0, 90.0, 5.0))
            };
            aloft(&l, Vec3::new(x, 40.0, 2.0))
        };
        let walk: Vec<f32> = (0..600).map(|i| from(i as f32 * 0.25, 0.7)).collect();
        let step = walk.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        assert!(step < 0.01, "a jump of {step}");
        let (low, high) = walk.iter().fold((1.0f32, 0.0f32), |(l, h), v| (l.min(*v), h.max(*v)));
        assert!(high - low > 0.05, "{low} to {high}");
        // the world moves by a region: nothing else does
        for at in [Vec2::new(3.0, 250.0), Vec2::new(-40.0, 12.5), Vec2::new(511.0, 0.2)] {
            for shift in [Vec2::new(256.0, 0.0), Vec2::new(-256.0, 512.0)] {
                assert!((crystals(at) - crystals(at + shift)).abs() < 1e-3);
            }
        }
    }

    #[test]
    fn nothing_shows_at_the_lamp_under_it_over_it_or_past_the_draw_distance() {
        let l = lamp(Vec3::new(50.0, 0.0, 5.0));
        let shows = |eye: Vec3| quad(&l, 1.0, &LOOK, &view(eye)).is_some();
        assert!(shows(Vec3::new(20.0, 0.0, 2.0)));
        assert!(!shows(Vec3::new(48.0, 0.0, 4.0)), "beside it");
        assert!(!shows(Vec3::new(39.0, 0.0, 5.0)), "a lamp close by");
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
    fn a_ray_from_a_lamp_meets_what_is_drawn_but_its_own_bulb() {
        // both prims are the flat top of a box, half a metre over its middle
        let (mut world, mut scene, prim) = lit_scene();
        let back = world.objects.index_of_uuid(&crate::demo::action_id(971)).expect("the second prim");
        let at = Vec3::new(30.0, 30.0, 50.0);
        let up = glam::Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let put = |world: &mut World, scene: &mut Scene, idx: usize, pos: Vec3, rotation: glam::Quat| {
            let o = world.objects.get_mut(idx).unwrap();
            (o.position, o.rotation) = (pos, rotation);
            (scene.gpu[idx].center, scene.gpu[idx].radius) = (pos, 1.0);
            scene.pick.set(idx, super::super::hover::PickEntry::of(&scene.gpu[idx]));
        };
        let (dark, bright) = (
            Shine::default(),
            Shine {
                bright: true,
                emissive: false,
            },
        );
        let over = |world: &World, scene: &Scene, shine: Shine| scene.meets(world, prim, (at, Vec3::Z), COVER_REACH, false, &|_| shine);
        put(&mut world, &mut scene, prim, at, up);
        put(&mut world, &mut scene, back, at + Vec3::X * 3.0, up);
        assert!(!over(&world, &scene, dark), "the top of the prim the light is in");
        put(&mut world, &mut scene, back, at + Vec3::Z * 0.2, up);
        assert!(over(&world, &scene, dark), "another prim just over it");
        assert!(over(&world, &scene, bright), "lit or not");
        put(&mut world, &mut scene, back, at + Vec3::Z * 60.0, up);
        assert!(!over(&world, &scene, dark), "too far");
        put(&mut world, &mut scene, back, at - Vec3::Z * 5.0, up);
        assert!(!over(&world, &scene, dark), "under it");
        // all in all: a small cap, then the same as a roof
        let covers = |world: &World, scene: &Scene| {
            let shine = |_| Shine::default();
            covered(
                at,
                0.2,
                |from, far| scene.meets(world, prim, (from, Vec3::Z), far, false, &shine),
                |along, far| scene.meets(world, prim, (at, along), far, true, &shine),
            )
        };
        put(&mut world, &mut scene, back, at + Vec3::Z * 0.2, up);
        assert!(!covers(&world, &scene), "a cap");
        put(&mut world, &mut scene, back, at + Vec3::Z * 20.0, up);
        assert!(covers(&world, &scene), "a roof");
        // an invisible one, by its colour or its texture, is not there
        scene.gpu[back].faces[0].pass = Pass::Hidden;
        assert!(!over(&world, &scene, dark), "never drawn");
        scene.gpu[back].faces[0].pass = Pass::Opaque;
        let clear = |world: &mut World, scene: &mut Scene, alpha: f32| {
            let te = world.objects.get_mut(back).unwrap().te.as_mut().expect("its texture entry");
            for face in &mut std::sync::Arc::make_mut(te).faces {
                face.color[3] = alpha;
            }
            scene.gpu[back].faces[0].te_alpha = alpha;
        };
        clear(&mut world, &mut scene, 0.0);
        assert!(!over(&world, &scene, dark), "invisible, drawn while it is selected");
        scene.gpu[back].faces[0].pbr_alpha = Some(0);
        assert!(over(&world, &scene, dark), "a glTF material over an invisible colour");
        scene.gpu[back].faces[0].pbr_alpha = None;
        clear(&mut world, &mut scene, 1.0);
        // worn by someone who flies over it
        scene.gpu[back].owner_avatar = Some(0);
        assert!(!over(&world, &scene, dark), "worn");
        scene.gpu[back].owner_avatar = None;
        // beside it: a wall half a metre away, then a pane of glass
        put(&mut world, &mut scene, back, at + Vec3::X, glam::Quat::IDENTITY);
        let aside = |world: &World, scene: &Scene, along: Vec3, far: f32, solid: bool| {
            scene.meets(world, prim, (at, along), far, solid, &|_| Shine::default())
        };
        assert!(aside(&world, &scene, Vec3::X, 1.0, true) && aside(&world, &scene, Vec3::X, 1.0, false));
        assert!(!aside(&world, &scene, Vec3::X, 0.4, true), "farther than looked for");
        assert!(!aside(&world, &scene, Vec3::NEG_X, 1.0, true), "the other way");
        clear(&mut world, &mut scene, 0.5);
        assert!(!aside(&world, &scene, Vec3::X, 1.0, true), "the light goes through glass");
        assert!(aside(&world, &scene, Vec3::X, 1.0, false), "which is there all the same");
        scene.gpu[back].faces[0].pbr_alpha = Some(2);
        assert!(!aside(&world, &scene, Vec3::X, 1.0, true), "and through what is cut out");
        scene.gpu[back].faces[0].pbr_alpha = None;
        clear(&mut world, &mut scene, 1.0);
        // the same prim, now of the lamp's own linkset: a cap, or its bulb
        world.objects.get_mut(back).unwrap().parent_id = world.objects.get(prim).unwrap().key.local_id;
        assert_eq!(world.objects.linkset_root(back), prim);
        put(&mut world, &mut scene, back, up.inverse() * (Vec3::Z * 0.2), glam::Quat::IDENTITY);
        scene.gpu[back].center = at + Vec3::Z * 0.2;
        scene.pick.set(back, super::super::hover::PickEntry::of(&scene.gpu[back]));
        assert!(over(&world, &scene, dark), "the cap of the lamp");
        assert!(!over(&world, &scene, bright), "its bulb, around the light");
        // a mesh that is the whole lamp: its own top is over the light
        world.objects.get_mut(back).unwrap().parent_id = 0;
        put(&mut world, &mut scene, back, at + Vec3::X * 3.0, up);
        world.objects.get_mut(prim).unwrap().volume.sculpt = Some(aurora_prim::params::SculptParams {
            texture: Uuid::from_u128(5),
            sculpt_type: aurora_prim::params::LL_SCULPT_TYPE_MESH,
        });
        assert!(over(&world, &scene, dark), "the top of a lamp in one mesh");
        assert!(!over(&world, &scene, bright), "a bulb in one mesh");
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
            scene.draw_light_pillars(world, look, &v, &|_| Shine::default(), &mut out);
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
