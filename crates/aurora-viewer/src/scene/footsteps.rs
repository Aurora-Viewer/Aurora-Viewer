// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] newview/llvoavatar.cpp,
//   llcharacter/llanimationstates.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// December 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! Aurora Weather: footsteps that crunch in lying snow, splash in puddles
//! and sound wet on wet ground (Ambient channel). The Second Life viewer
//! plays a step when a foot lands while the simulator signals a walk, a run
//! or a landing (`LLVOAvatar::updateFootstepSounds`, indra/newview/
//! llvoavatar.cpp); Aurora plays a weather take there instead when the
//! ground under the foot has one.
//! Aurora has no normal step yet (TASKS.md, "avatar footsteps"): a foot
//! landing where the weather has nothing plays nothing.
//!
//! A landing is the ankle's height over the ground under it, as the Second
//! Life viewer measures it (terrain and the simulator's contact plane,
//! `resolveHeightAgent`), against its own lowest over the last 0.75 to 1.5 s
//! (`FootfallDetector`), so heels, a hover height or an AO that keeps the
//! ankles off the ground still step. The ground's surface is chosen as the renderer
//! draws it (`choose_step`): lying snow from the weather's memory and its
//! patches (env.wgsl `snow_covers`), a puddle from its noise pattern (env.wgsl
//! `rain_wet_surface`), else wet ground; only out in the open (a ray up from
//! the ground, past what avatars wear) and above the water. Avatars within
//! 30 m of the camera; my own steps play at the ear.
//!
//! The steps are Aurora's own cuts of CC0 recordings (assets/rain/README.md).
//!
//! The ground is two lookups a foot a frame (a heightmap and a plane), only
//! for avatars walking near while some surface could sound; the ray up goes
//! only with a landing. The takes decode once, on a thread.

use super::Scene;
use super::sounds::{Listener, SoundManager};
use crate::world::World;
use aurora_audio::{AudioEngine, Channel, SoundClip};
use glam::{Vec2, Vec3};
use std::collections::HashMap;
use std::sync::{Once, OnceLock};
use std::time::Instant;
use uuid::Uuid;

const PUDDLE: [&[u8]; 4] = [
    include_bytes!("../../../../assets/rain/puddle-step-1.ogg"),
    include_bytes!("../../../../assets/rain/puddle-step-2.ogg"),
    include_bytes!("../../../../assets/rain/puddle-step-3.ogg"),
    include_bytes!("../../../../assets/rain/puddle-step-4.ogg"),
];
const WET: [&[u8]; 3] = [
    include_bytes!("../../../../assets/rain/wet-step-1.ogg"),
    include_bytes!("../../../../assets/rain/wet-step-2.ogg"),
    include_bytes!("../../../../assets/rain/wet-step-3.ogg"),
];
const SNOW: [&[u8]; 6] = [
    include_bytes!("../../../../assets/rain/snow-step-1.ogg"),
    include_bytes!("../../../../assets/rain/snow-step-2.ogg"),
    include_bytes!("../../../../assets/rain/snow-step-3.ogg"),
    include_bytes!("../../../../assets/rain/snow-step-4.ogg"),
    include_bytes!("../../../../assets/rain/snow-step-5.ogg"),
    include_bytes!("../../../../assets/rain/snow-step-6.ogg"),
];

/// What the step sounds like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Surface {
    /// Nothing of the weather: no step (the Second Life viewer's own is not
    /// played by Aurora yet).
    Normal,
    Snow,
    Puddle,
    Wet,
}

impl Surface {
    /// The gain of each kind, times 0.85 to 1.15 a step.
    fn gain(self) -> f32 {
        match self {
            Surface::Normal => 0.0,
            Surface::Snow => 0.5,
            Surface::Puddle => 0.6,
            Surface::Wet => 0.4,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Surface::Normal => "normal",
            Surface::Snow => "snow",
            Surface::Puddle => "puddle",
            Surface::Wet => "wet",
        }
    }
}

/// The animations a step is heard with (AGENT_FOOTSTEP_ANIMS, llvoavatar.cpp).
const STEP_ANIMS: [Uuid; 3] = [
    crate::own_motion::ANIM_WALK,
    crate::own_motion::ANIM_RUN,
    // ANIM_AGENT_LAND (indra/llcharacter/llanimationstates.cpp)
    uuid::uuid!("7a17b059-12b2-41b1-570a-186368b6aa6f"),
];
/// Avatars farther than this from the camera keep the normal step (m).
const STEP_RANGE: f32 = 30.0;
/// The ray up for cover from the ground under a foot (m).
const COVER_RAY: f32 = 60.0;
/// Snow thinner than this lying is no snow step.
const MIN_SNOW: f32 = 0.15;
/// Wet ground from this much standing water (the renderer's soaked mean,
/// `heavy * 2.2 - 0.15`, passes a half here).
const MIN_WET: f32 = 0.3;
/// Puddles only on ground this level (normal z; the renderer's 0.985 less a
/// margin).
const PUDDLE_LEVEL_Z: f32 = 0.98;
/// Voice ids, apart from the rain's, the thunder's and the world sounds'.
const VOICE_BASE: u64 = 0x7374_6570_0000_0000;
const VOICES: u64 = 32;

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

// ---------------------------------------------------------------- the ground

/// common.wgsl `water_hash_u32`.
fn water_hash_u32(value: u32) -> f32 {
    let mut h = value;
    h = (h ^ (h >> 16)).wrapping_mul(0x7feb_352d);
    h = (h ^ (h >> 15)).wrapping_mul(0x846c_a68b);
    ((h ^ (h >> 16)) >> 8) as f32 / 16_777_216.0
}

/// common.wgsl `water_fx_noise` (the x of `water_fx_hash`).
fn water_fx_noise(p: Vec2) -> f32 {
    let hash = |q: Vec2| water_hash_u32(q.x.to_bits() ^ q.y.to_bits().wrapping_mul(0x9e37_79b9));
    let i = p.floor();
    let f = p - i;
    let w = f * f * (Vec2::splat(3.0) - 2.0 * f);
    let a = hash(i);
    let b = hash(i + Vec2::X);
    let c = hash(i + Vec2::Y);
    let d = hash(i + Vec2::ONE);
    let top = a + (b - a) * w.x;
    let bottom = c + (d - c) * w.x;
    top + (bottom - top) * w.y
}

/// The puddles' pattern at `xy` (render space), as env.wgsl
/// `rain_wet_surface` draws them: its low spots fill first.
pub(crate) fn puddle_shape(xy: Vec2) -> f32 {
    water_fx_noise(xy * 0.16) * 0.7 + water_fx_noise(xy * 0.55) * 0.3
}

/// How much of a puddle `shape` is with `standing` water (0..1): env.wgsl
/// `rain_wet_surface`'s pool level, without the terrain's dips and bumps.
pub(crate) fn puddle_at(shape: f32, standing: f32) -> f32 {
    let pool_level = 0.78 + (0.53 - 0.78) * standing.clamp(0.0, 1.0).sqrt();
    smoothstep(0.0, 0.05, shape - pool_level)
}

/// env.wgsl `rain_hash`.
fn rain_hash(n: u32) -> u32 {
    let mut x = n.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    x = ((x >> ((x >> 28) + 4)) ^ x).wrapping_mul(277_803_737);
    (x >> 22) ^ x
}

/// env.wgsl `snow_noise`.
// shortcut: the shader's `a * k ^ b * m` is read with Rust's (and C's)
// precedence, the products first; if lying snow and its steps ever disagree
// on a dusting's patches, check how naga groups it.
fn snow_noise(p: Vec2) -> f32 {
    let cell = |x: f32, y: f32| {
        let h = rain_hash((x as i32 as u32).wrapping_mul(73_856_093) ^ (y as i32 as u32).wrapping_mul(19_349_663));
        (h & 0x00ff_ffff) as f32 / 16_777_216.0
    };
    let i = p.floor();
    let f = p - i;
    let u = f * f * (Vec2::splat(3.0) - 2.0 * f);
    let (a, b) = (cell(i.x, i.y), cell(i.x + 1.0, i.y));
    let (c, d) = (cell(i.x, i.y + 1.0), cell(i.x + 1.0, i.y + 1.0));
    let top = a + (b - a) * u.x;
    let bottom = c + (d - c) * u.x;
    top + (bottom - top) * u.y
}

/// The lying snow's patches at `xy` (env.wgsl `snow_covers`): a dusting
/// fills their low spots first.
pub(crate) fn snow_patches(xy: Vec2) -> f32 {
    snow_noise(xy * 2.3) * 0.65 + snow_noise(xy * 9.1) * 0.35
}

/// How whole snow `lying` deep (0..1, its slope's share taken) covers the
/// ground at `patches` (env.wgsl `snow_covers`, the detail texture's lumps
/// at their mean, nothing pressed into it).
pub(crate) fn snow_cover_at(patches: f32, lying: f32) -> f32 {
    let gathered = lying * 1.3;
    smoothstep(patches * 0.9, patches * 0.9 + 0.25, gathered).max(smoothstep(0.4, 0.65, lying))
}

/// The weather on the ground, the same everywhere this frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GroundWeather {
    /// The Weather window's main switch.
    pub on: bool,
    /// Snow lies where it may ("Snow settles"), this deep in the open
    /// (0..1, `RenderStats::snow_depth`).
    pub snow_lying: bool,
    pub snow_depth: f32,
    /// The puddles' setting.
    pub puddles: bool,
    /// Water stands this high in the open (0..1,
    /// `RenderStats::standing_water`).
    pub standing_water: f32,
    /// The water is liquid: no snow falls nor lies (in snow the puddles
    /// are ice, and ice is no splash).
    pub liquid: bool,
}

impl GroundWeather {
    /// Some ground could have a weather step.
    fn may_step(&self) -> bool {
        self.on && ((self.snow_lying && self.snow_depth >= MIN_SNOW) || (self.liquid && self.standing_water > 0.0))
    }
}

/// The ground under one foot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct StepGround {
    /// `puddle_shape` and `snow_patches` there.
    pub puddle_shape: f32,
    pub snow_patches: f32,
    /// Its facing's z.
    pub normal_z: f32,
    /// Nothing over it within `COVER_RAY`.
    pub outdoors: bool,
    /// Under the water line, or within 5 cm of it: the renderer draws
    /// nothing of the weather there.
    pub below_water: bool,
}

/// The step for Aurora's ground, as the renderer draws it: snow before a puddle before wet ground, outdoors and above the water only.
pub(crate) fn choose_step(w: &GroundWeather, g: &StepGround) -> Surface {
    if !w.on || !g.outdoors || g.below_water {
        return Surface::Normal;
    }
    // (lying only on what faces up enough: env.wgsl `snow_lies`'s slope)
    let lying = w.snow_depth * smoothstep(0.55, 0.85, g.normal_z);
    if w.snow_lying && w.snow_depth >= MIN_SNOW && snow_cover_at(g.snow_patches, lying) > 0.5 {
        return Surface::Snow;
    }
    if !w.liquid {
        return Surface::Normal;
    }
    if w.puddles && g.normal_z >= PUDDLE_LEVEL_Z && puddle_at(g.puddle_shape, w.standing_water) > 0.5 {
        return Surface::Puddle;
    }
    if w.standing_water > MIN_WET {
        return Surface::Wet;
    }
    Surface::Normal
}

// ---------------------------------------------------------------- the steps

/// A take at random, never the one before.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TakePicker {
    last: usize,
}

impl Default for TakePicker {
    fn default() -> Self {
        TakePicker { last: usize::MAX }
    }
}

impl TakePicker {
    /// One of `count` takes for `r` in 0..1.
    pub fn pick(&mut self, count: usize, r: f32) -> usize {
        if count == 0 {
            return 0;
        }
        let t = if count < 2 || self.last >= count {
            ((r * count as f32) as usize).min(count - 1)
        } else {
            let t = ((r * (count - 1) as f32) as usize).min(count - 2);
            if t >= self.last { t + 1 } else { t }
        };
        self.last = t;
        t
    }
}

/// A foot landing, relative to its own lowest elevation over the last 0.75
/// to 1.5 s (two 0.75 s buckets), so heels, a hover height or an AO that
/// keeps the ankle off the ground still step. A landing is the elevation falling to 0.05 m over
/// that baseline after being 0.08 m over it; a baseline at or below 0 is the
/// Second Life viewer's rule (a step at 0.05 m or less after being above
/// it). A gap over 1.5 s (no step animation) starts afresh.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FootfallDetector {
    min_now: f32,
    min_before: f32,
    bucket_start: f64,
    raised: bool,
}

impl Default for FootfallDetector {
    fn default() -> Self {
        FootfallDetector {
            min_now: 0.0,
            min_before: 0.0,
            bucket_start: -1.0,
            raised: false,
        }
    }
}

impl FootfallDetector {
    const BUCKET_SECS: f64 = 0.75;
    const LAND: f32 = 0.05;
    const LIFT: f32 = 0.08;

    pub fn baseline(&self) -> f32 {
        self.min_now.min(self.min_before).max(0.0)
    }

    /// The foot `elev` m over its ground at `now` (s): true on a landing.
    pub fn update(&mut self, elev: f32, now: f64) -> bool {
        if self.bucket_start < 0.0 || now - self.bucket_start > 2.0 * Self::BUCKET_SECS {
            self.min_now = elev;
            self.min_before = elev;
            self.bucket_start = now;
            self.raised = false;
        } else if now - self.bucket_start >= Self::BUCKET_SECS {
            self.min_before = self.min_now.min(elev);
            self.min_now = elev;
            self.bucket_start = now;
        } else {
            self.min_now = self.min_now.min(elev);
        }
        let base = self.baseline();
        // flat feet raise above 0.05 m as before; the margin grows smoothly
        // to 0.08 m with a raised baseline (heels, hover)
        if elev > base + Self::LAND + (Self::LIFT - Self::LAND).min(base.max(0.0)) {
            self.raised = true;
            return false;
        }
        if self.raised && elev <= base + Self::LAND {
            self.raised = false;
            return true;
        }
        false
    }
}

struct Clips {
    puddle: Vec<SoundClip>,
    wet: Vec<SoundClip>,
    snow: Vec<SoundClip>,
}

fn load() -> Option<Clips> {
    let decode = |kind: &str, takes: &[&[u8]]| -> Vec<SoundClip> {
        takes
            .iter()
            .enumerate()
            .filter_map(|(i, b)| SoundClip::decode(b).map_err(|e| log::warn!("footstep {kind} {}: {e}", i + 1)).ok())
            .collect()
    };
    let clips = Clips {
        puddle: decode("puddle", &PUDDLE),
        wet: decode("wet", &WET),
        snow: decode("snow", &SNOW),
    };
    (!clips.puddle.is_empty() && !clips.wet.is_empty() && !clips.snow.is_empty()).then_some(clips)
}

/// The takes, once decoded (none until then, or if they cannot be).
fn clips() -> Option<&'static Clips> {
    static CLIPS: OnceLock<Option<Clips>> = OnceLock::new();
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        std::thread::spawn(|| {
            let _ = CLIPS.set(load());
        });
    });
    CLIPS.get().and_then(Option::as_ref)
}

/// What the footsteps depend on, this frame.
pub struct FootstepInput {
    pub ground: GroundWeather,
    pub camera: Vec3,
    /// In the world, not a silent demo, the Ambient channel heard.
    pub audible: bool,
}

/// One avatar's feet.
#[derive(Default)]
struct Feet {
    detectors: [FootfallDetector; 2],
    takes: TakePicker,
}

#[derive(Default)]
pub struct Footsteps {
    feet: HashMap<Uuid, Feet>,
    start: Option<Instant>,
    next_voice: u64,
    next_log: f64,
    /// The takes' and gains' draws (xorshift, as the thunder's).
    seed: u64,
}

impl Footsteps {
    /// 0..1, uniform.
    fn random(&mut self) -> f32 {
        if self.seed == 0 {
            self.seed = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0x9e37_79b9_7f4a_7c15, |d| d.as_nanos() as u64 | 1);
        }
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed >> 40) as f32 / (1u64 << 24) as f32
    }

    pub fn update(
        &mut self,
        scene: &Scene,
        world: &World,
        engine: Option<&AudioEngine>,
        listener: &Listener,
        input: &FootstepInput,
        now: Instant,
    ) {
        let Some(engine) = engine.filter(|_| input.audible && input.ground.may_step()) else {
            self.feet.clear();
            return;
        };
        let Some(clips) = clips() else {
            return;
        };
        let t = now.duration_since(*self.start.get_or_insert(now)).as_secs_f64();
        let mut seen = Vec::new();
        for (idx, o) in world.objects.avatars() {
            let id = o.full_id;
            let walking = world.animations_of(&id).iter().any(|a| STEP_ANIMS.contains(&a.id));
            // (seated, or my own flying: `legacy_grounding_frame` has none)
            let frame = walking.then(|| scene.legacy_grounding_frame(world, idx, now)).flatten();
            let Some(frame) = frame else {
                continue;
            };
            let Some((root, _, _)) = Scene::object_transform(world, idx, now, 0) else {
                continue;
            };
            if root.distance(input.camera) > STEP_RANGE {
                continue;
            }
            seen.push(id);
            let mut landed = None;
            for (k, name) in ["mFootLeft", "mFootRight"].into_iter().enumerate() {
                let Some(ankle) = scene.joint_world(world, &id, name, now) else {
                    continue;
                };
                // the ankle over its ground (resolveHeightAgent), as the
                // Second Life viewer measures it
                let Some(ground) = scene.legacy_ground_surface(world, frame, ankle) else {
                    continue;
                };
                let elev = (ankle.z - ground.position.z).max(-0.2);
                // (both landing: the right foot's, as there)
                if self.feet.entry(id).or_default().detectors[k].update(elev, t) {
                    landed = Some((ankle, ground.position, ground.normal));
                }
            }
            let Some((ankle, ground, normal)) = landed else {
                continue;
            };
            // the Second Life viewer's gates: the avatar's object sounds
            // muted, a parcel that keeps its sounds in
            if world.mutes.sounds_muted(&id) || !world.can_hear_sound(ankle) {
                continue;
            }
            let probe = StepGround {
                puddle_shape: puddle_shape(ground.truncate()),
                snow_patches: snow_patches(ground.truncate()),
                normal_z: normal.z,
                outdoors: true,
                below_water: ground.z < world.main_water_height() + 0.05,
            };
            let mut surface = choose_step(&input.ground, &probe);
            // the ray only when a weather step could play; past what avatars
            // wear (someone's hat is not a roof over their feet)
            let outdoors = surface == Surface::Normal || !scene.covered_above(world, ground + Vec3::Z * 0.1, COVER_RAY, false);
            if !outdoors {
                surface = choose_step(&input.ground, &StepGround { outdoors, ..probe });
            }
            if surface == Surface::Normal {
                continue;
            }
            let (r_take, r_gain) = (self.random(), self.random());
            let feet = self.feet.entry(id).or_default();
            let takes = match surface {
                Surface::Snow => &clips.snow,
                Surface::Puddle => &clips.puddle,
                _ => &clips.wet,
            };
            let take = feet.takes.pick(takes.len(), r_take);
            let gain = surface.gain() * (0.85 + 0.3 * r_gain);
            // my own at the ear: at the foot, a camera 3 to 30 m behind left
            // a few percent of the gain
            let own = id == world.agent_id;
            let gains = if own {
                (gain, gain)
            } else {
                SoundManager::gains(listener, ankle, gain)
            };
            let voice = VOICE_BASE + self.next_voice % VOICES;
            self.next_voice += 1;
            engine.play_world(voice, Channel::Ambient, &takes[take], false, gains);
            if t >= self.next_log {
                self.next_log = t + 1.0;
                log::info!(
                    "footstep {} take {} gain {gain:.2} ({} at {:.1} m, normal z {:.2}, snow {:.2}, water {:.2})",
                    surface.name(),
                    take + 1,
                    if own { "self" } else { "other" },
                    ankle.distance(listener.pos),
                    normal.z,
                    input.ground.snow_depth,
                    input.ground.standing_water,
                );
            }
        }
        // the avatars gone or out of reach start afresh
        self.feet.retain(|id, _| seen.contains(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn weather() -> GroundWeather {
        GroundWeather {
            on: true,
            snow_lying: true,
            snow_depth: 0.6,
            puddles: true,
            standing_water: 1.0,
            liquid: true,
        }
    }

    fn ground() -> StepGround {
        StepGround {
            puddle_shape: 1.0,
            snow_patches: 0.5,
            normal_z: 0.98,
            outdoors: true,
            below_water: false,
        }
    }

    #[test]
    fn the_puddle_noise_is_the_shaders_in_range() {
        for y in 0..64 {
            for x in 0..64 {
                let p = Vec2::new(x as f32 * 0.73 - 20.0, y as f32 * 0.41 + 100.0);
                let n = water_fx_noise(p);
                assert!((0.0..=1.0).contains(&n), "{n}");
                assert!((0.0..=1.0).contains(&snow_noise(p)));
            }
        }
        // a cell's corner is its hash
        let corner = water_hash_u32(5.0f32.to_bits() ^ 9.0f32.to_bits().wrapping_mul(0x9e37_79b9));
        assert!((water_fx_noise(Vec2::new(5.0, 9.0)) - corner).abs() < 1e-6);
    }

    #[test]
    fn puddles_fill_the_low_spots_first_and_spread_with_the_water() {
        for level in [0.1, 0.5, 1.0] {
            let pool = 0.78 + (0.53 - 0.78) * f32::sqrt(level);
            assert_eq!(puddle_at(pool - 0.01, level), 0.0);
            assert_eq!(puddle_at(pool + 0.06, level), 1.0);
        }
        let mut before = -1.0;
        for i in 0..=20 {
            let v = puddle_at(0.6, i as f32 / 20.0);
            assert!(v >= before, "monotone in the water");
            before = v;
        }
    }

    #[test]
    fn a_dusting_is_patchy_and_settled_snow_whole() {
        let (mut bare, mut covered) = (false, false);
        for i in 0..=100 {
            let p = i as f32 / 100.0;
            assert_eq!(snow_cover_at(p, 0.0), 0.0, "none at 0");
            assert_eq!(snow_cover_at(p, 0.7), 1.0, "whole at 0.7");
            let v = snow_cover_at(p, 0.15);
            bare |= v == 0.0;
            covered |= v > 0.8;
        }
        assert!(bare && covered, "a mix at 0.15");
    }

    #[test]
    fn snow_beats_a_puddle_beats_wet_ground_and_the_gates() {
        let w = weather();
        let g = ground();
        assert_eq!(choose_step(&w, &g), Surface::Snow);
        let rain = GroundWeather { snow_lying: false, ..w };
        assert_eq!(choose_step(&rain, &g), Surface::Puddle);
        let no_puddles = GroundWeather { puddles: false, ..rain };
        assert_eq!(choose_step(&no_puddles, &g), Surface::Wet);
        let indoors = StepGround { outdoors: false, ..g };
        for w in [w, rain, no_puddles] {
            assert_eq!(choose_step(&w, &indoors), Surface::Normal, "indoors");
        }
        let steep = StepGround { normal_z: 0.5, ..g };
        assert_ne!(choose_step(&w, &steep), Surface::Snow, "steep: no snow");
        let tilted = StepGround { normal_z: 0.9, ..g };
        assert_eq!(choose_step(&w, &tilted), Surface::Snow, "tilted: snow");
        assert_eq!(choose_step(&rain, &tilted), Surface::Wet, "tilted: no puddle");
        let gentle = StepGround { normal_z: 0.975, ..g };
        assert_eq!(choose_step(&rain, &gentle), Surface::Wet, "normal z 0.975: no puddle");
        assert_eq!(choose_step(&GroundWeather { on: false, ..w }, &g), Surface::Normal, "weather off");
        let thin = GroundWeather { snow_depth: 0.1, ..w };
        assert_ne!(choose_step(&thin, &g), Surface::Snow, "0.1 lying: no snow");
        let damp = GroundWeather {
            standing_water: 0.2,
            ..no_puddles
        };
        assert_eq!(choose_step(&damp, &g), Surface::Normal, "0.2 standing: not wet");
        // ice: no splash, no wet step
        let frozen = GroundWeather { liquid: false, ..rain };
        assert_eq!(choose_step(&frozen, &g), Surface::Normal);
    }

    #[test]
    fn below_the_water_line_no_weather_step_plays() {
        let mut w = weather();
        let under = StepGround {
            normal_z: 1.0,
            below_water: true,
            ..ground()
        };
        assert_eq!(choose_step(&w, &under), Surface::Normal, "snow");
        w.snow_lying = false;
        assert_eq!(choose_step(&w, &under), Surface::Normal, "puddle");
        w.puddles = false;
        assert_eq!(choose_step(&w, &under), Surface::Normal, "wet");
        assert_eq!(
            choose_step(
                &w,
                &StepGround {
                    below_water: false,
                    ..under
                }
            ),
            Surface::Wet
        );
    }

    #[test]
    fn a_take_never_repeats_and_every_take_comes() {
        let mut picker = TakePicker::default();
        let mut seen = [false; 6];
        let mut before = usize::MAX;
        let mut r = 0.123f32;
        for _ in 0..1000 {
            r = (r * 9.7 + 0.31).fract();
            let t = picker.pick(6, r);
            assert!(t < 6 && t != before);
            seen[t] = true;
            before = t;
        }
        assert!(seen.iter().all(|s| *s));
        assert_eq!(TakePicker::default().pick(1, 0.5), 0);
    }

    /// A foot's elevation over 5 s at 60 fps: lowest at `low`, lifted by up
    /// to `lift` for half of each 1 s stride.
    fn footfalls(low: f32, lift: f32, phase: f32, jitter: f32) -> u32 {
        let mut d = FootfallDetector::default();
        let mut steps = 0;
        for i in 0..300 {
            let t = i as f64 / 60.0;
            let e = low + lift * ((std::f64::consts::TAU * (t + phase as f64)).sin() as f32).max(0.0) + jitter * (t * 97.0).sin() as f32;
            steps += u32::from(d.update(e, t));
        }
        steps
    }

    #[test]
    fn heels_and_a_hover_step_once_a_foot_a_stride() {
        assert_eq!(footfalls(0.12, 0.15, 0.0, 0.0), 5);
        assert_eq!(footfalls(0.12, 0.15, 0.5, 0.0), 5);
        assert_eq!(footfalls(0.12, 0.15, 0.0, 0.01), 5, "heels with 1 cm of jitter");
        assert_eq!(footfalls(0.4, 0.12, 0.0, 0.0), 5, "hovering 0.4 m");
    }

    #[test]
    fn standing_still_or_jitter_is_no_step_nor_a_restart_after_a_gap() {
        assert_eq!(footfalls(0.12, 0.0, 0.0, 0.0), 0);
        assert_eq!(footfalls(0.12, 0.0, 0.0, 0.02), 0, "2 cm of jitter");
        let mut d = FootfallDetector::default();
        assert!(!d.update(0.3, 0.0), "lifted");
        assert!(!d.update(0.12, 3.0), "down 3 s later, without the walk");
    }

    #[test]
    fn flat_feet_step_as_the_second_life_viewers_rule_once_warmed_up() {
        for phase in [0.0, 0.3, 0.5] {
            let mut d = FootfallDetector::default();
            let (mut was_down, mut steps) = (true, 0);
            for i in 0..300 {
                let t = i as f64 / 60.0;
                let e = (0.2 * (std::f64::consts::TAU * (t + phase)).sin() as f32 + 0.003 * (t * 97.0).sin() as f32).max(-0.02);
                let down = e <= 0.05;
                let old = down && !was_down;
                was_down = down;
                let step = d.update(e, t);
                // (a cold start takes its first baseline from the first sample)
                if t < 1.5 {
                    continue;
                }
                assert_eq!(step, old, "the same frame at {t}");
                steps += u32::from(old);
            }
            assert!(steps >= 3);
        }
    }

    #[test]
    fn feet_resting_a_few_millimetres_up_step_on_a_shallow_lift() {
        let mut d = FootfallDetector::default();
        let mut steps = 0;
        for i in 0..300 {
            let t = i as f64 / 60.0;
            // 0.005 to 0.075 m, 1 Hz
            let e = 0.005 + 0.035 * (1.0 - (std::f64::consts::TAU * t).cos() as f32);
            let step = d.update(e, t);
            if t >= 1.5 {
                steps += u32::from(step);
            }
        }
        assert!((3..=4).contains(&steps), "{steps}");
    }

    #[test]
    fn the_recordings_decode() {
        let clips = load().expect("the takes decode");
        assert_eq!((clips.puddle.len(), clips.wet.len(), clips.snow.len()), (4, 3, 6));
    }
}
