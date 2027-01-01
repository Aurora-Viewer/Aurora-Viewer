//! Photo quality: while the photo window is open with its "Photo quality"
//! switch on, the graphics settings are raised to the most Aurora renders
//! (draw distance, levels of detail, every avatar in full, shadows,
//! ambient occlusion, reflections at full resolution, anisotropy), the
//! textures in view are loaded at full resolution and the photo itself is
//! drawn at twice its size (`app::snapshot`), the user's own values set
//! aside.
//! Firestorm has no such switch: its Phototools change the real settings
//! for good. Here the user's values are what is saved while the boost is
//! on (`Settings::save`), and they come back when the window closes.
//!
//! When video memory is tight the boost lowers itself to stay under the
//! budget the driver grants (#1374: a busy region after hours in-world,
//! 4,431 MB taken of a budget fallen to 5,280 MB, textures at pressure
//! 6 / 7; MSAA 8x at 3440 x 1369 and the rest of the boost wanted about
//! 1.4 GB more, and the GPU was lost 1.4 s later). See [`plan`].

use crate::graphics_presets::{BlendMethod, Values};
use crate::scene::texture_budget::MAX_PRESSURE;
use crate::settings::Settings;
use std::collections::BTreeSet;

/// The user's values while the boost is on.
#[derive(Debug, Clone, PartialEq)]
pub struct Held {
    values: Values,
    /// The shadows switch, which the level's values do not carry.
    shadows: bool,
    /// What the boost wrote; a setting found otherwise was changed by the
    /// user (Preferences) and is theirs from then on.
    boosted: Values,
    boosted_shadows: bool,
    /// The settings the user changed while the boost is on: theirs, never
    /// moved by the video memory's steps (`Held::retarget`).
    adopted: BTreeSet<&'static str>,
}

/// Every field of `Values`, for `Held::sync`.
macro_rules! adopt {
    ($held:expr, $now:expr, $($f:ident),*) => {
        $(
            if $now.$f != $held.boosted.$f {
                $held.values.$f = $now.$f;
                $held.boosted.$f = $now.$f;
                $held.adopted.insert(stringify!($f));
            }
        )*
    };
}

/// Every field of `Values`, for `Held::retarget`: the step's value where
/// the setting is still the boost's.
macro_rules! steer {
    ($held:expr, $next:expr, $to:expr, $($f:ident),*) => {
        $(
            if !$held.adopted.contains(stringify!($f)) {
                $next.$f = $to.$f;
            }
        )*
    };
}

/// The fields both macros go through.
macro_rules! each_value {
    ($m:ident, $($args:expr),*) => {
        $m!(
            $($args),*,
            draw_distance,
            lod_factor,
            tree_lod_factor,
            max_avatars,
            max_complexity,
            max_particles,
            shadow_quality,
            projector_shadows,
            projector_shadow_limit,
            ssao,
            ao_method,
            gtao_quality,
            water_reflections,
            mirrors,
            ssr,
            reflection_probes,
            probe_count,
            antialiasing,
            blend_order,
            anisotropy,
            sharpen,
            glow,
            avatar_physics_detail,
            hdr_emissive,
            pbr_enabled,
            max_texture_resolution,
            local_light_count,
            effects
        )
    };
}

impl Held {
    /// The user's current values without cloning the entire preferences or
    /// their saved profile library for the FPS hover card's active marker.
    pub(crate) fn user_values(&self, s: &Settings) -> (Values, bool) {
        let mut user = self.clone();
        user.sync(s);
        (user.values, user.shadows)
    }

    /// A setting the user changed while the boost is on (in Preferences)
    /// becomes their value: it is kept when the boost ends, and no longer
    /// raised while it lasts.
    pub fn sync(&mut self, s: &Settings) {
        let now = Values::read(s);
        each_value!(adopt, self, now);
        if s.shadows != self.boosted_shadows {
            self.shadows = s.shadows;
            self.boosted_shadows = s.shadows;
            self.adopted.insert("shadows");
        }
    }

    /// The user's own values (with what they changed meanwhile, once
    /// `sync` has run) as the photo draws them, in the order of the
    /// transparent surfaces of its window: what the boost and its steps start
    /// from ([`ladder`]).
    pub fn photo(&self, s: &Settings) -> Values {
        in_photo_order(self.values, s)
    }

    /// Write `to` (a step of [`ladder`] of the user's values) in `s`, for
    /// every setting still the boost's: one the user changed meanwhile
    /// stays theirs. The order of the transparent surfaces is never the
    /// boost's: `to` holds the photo's, which is drawn over Preferences'
    /// (`light::drawn_order`).
    pub fn retarget(&mut self, s: &mut Settings, to: Values) {
        self.sync(s);
        let mut next = Values::read(s);
        let to = Values {
            blend_order: next.blend_order,
            ..to
        };
        each_value!(steer, self, next, to);
        let shadows = s.shadows;
        next.write(s);
        s.shadows = if self.adopted.contains("shadows") {
            shadows
        } else if s.shadow_quality == self.values.shadow_quality && s.shadow_quality != boosted(self.values).shadow_quality {
            // lowered back to the user's own level: their own switch with it
            self.shadows
        } else {
            s.shadow_quality > 0
        };
        self.boosted = Values::read(s);
        self.boosted_shadows = s.shadows;
    }

    /// Put the user's values back in `s` (the boost's end, or the copy that
    /// is saved).
    pub fn restore(&self, s: &mut Settings) {
        self.values.write(s);
        s.shadows = self.shadows;
    }
}

/// The most each setting goes to. The draw distance stays at 512 m on
/// purpose, below Aurora's 1,024 m (the Legacy Viewer's slider): every metre
/// beyond grows the ground's buffers by area ([`GROUND_BYTES_PER_M2`]), and a
/// boost must not run a photo out of video memory; a user already at 1,024 m
/// keeps it, since a boost never lowers a setting. The LOD factor goes to 4
/// (the Legacy Viewer allows 8 by hand). Every avatar is drawn in full (no
/// impostor up to Aurora's 100, no complexity limit): a photo shows people as
/// they are.
fn photo_maxima() -> Values {
    Values {
        draw_distance: 512.0,
        lod_factor: 4.0,
        // the top of Preferences' Trees slider
        tree_lod_factor: 1.0,
        max_avatars: 100,
        max_complexity: 0,
        shadow_quality: 4,
        projector_shadows: true,
        ssao: 2,
        water_reflections: 4,
        mirrors: 4,
        reflection_probes: 3,
        probe_count: 256,
        anisotropy: 16,
        ..crate::graphics_presets::deluxe_v45()
    }
}

/// `Settings::antialiasing` for MSAA 8x, the photo's anti-aliasing on top
/// of the supersampling (asked for by the user; the renderer takes the most
/// samples the GPU supports up to 8).
pub const MSAA_8X: u8 = 4;

/// `Settings::antialiasing` for SMAA.
pub const SMAA: u8 = 6;

/// The order of the transparent surfaces and the anti-aliasing a photo is
/// drawn with (`Settings::blend_order`, `antialiasing`), from the window's
/// own choice (Standard or Exact, `BlendMethod::for_photo`) and the `user`'s
/// two. The exact order keeps the precision chosen in Preferences, the finest
/// without one, and takes SMAA in place of MSAA, under which it cannot be
/// drawn (#4543). `exact`: the device can draw it
/// (`blend_order::exact_supported`); without it the photo is sorted and keeps
/// its MSAA.
pub fn photo_order(method: BlendMethod, user: (u8, u8), exact: bool) -> (u8, u8) {
    let (order, antialiasing) = user;
    let method = method.for_photo();
    match method {
        BlendMethod::Exact if !exact => (BlendMethod::Standard.order(order), antialiasing),
        BlendMethod::Exact if samples(antialiasing) > 1 => (method.order(order), SMAA),
        _ => (method.order(order), antialiasing),
    }
}

/// The `user`'s values in the order of the photo of `s`. Their MSAA stays,
/// even where the photo is drawn with SMAA in its place: that is done as it
/// is drawn (`light::drawn_order`), and written in the settings, a choice of
/// SMAA made meanwhile in Preferences would not be seen as theirs.
pub(super) fn in_photo_order(user: Values, s: &Settings) -> Values {
    in_order(user, s.snapshot.blend_order)
}

/// [`in_photo_order`] for a choice of the photo window.
pub fn in_order(user: Values, method: BlendMethod) -> Values {
    let own = (user.blend_order, user.antialiasing);
    let (blend_order, _) = photo_order(method, own, crate::scene::blend_order::exact_supported());
    Values { blend_order, ..user }
}

/// The boosted values: each one at the photo maxima, never lower than the
/// user's (an unlimited complexity stays unlimited), the anti-aliasing at
/// MSAA 8x. `user`: their values in the photo's order ([`Held::photo`]). The
/// particles, the screen-space reflections, the sharpening, the
/// glow and Aurora's effects (bloom, contact shadows, indirect light) stay
/// the user's own choices.
///
/// The exact blend order (1 to 4) keeps their anti-aliasing instead:
/// the renderer only runs the exact pass without multisampled targets, so
/// MSAA would silently fall back to the sorted order (#4543). Every other
/// order takes MSAA 8x as before.
pub fn boosted(user: Values) -> Values {
    let top = photo_maxima();
    Values {
        antialiasing: match user.blend_order {
            1..=crate::graphics_presets::BLEND_ORDER_FULL => user.antialiasing,
            _ => MSAA_8X,
        },
        draw_distance: user.draw_distance.max(top.draw_distance),
        lod_factor: user.lod_factor.max(top.lod_factor),
        tree_lod_factor: user.tree_lod_factor.max(top.tree_lod_factor),
        max_avatars: user.max_avatars.max(top.max_avatars),
        max_complexity: top.max_complexity,
        shadow_quality: user.shadow_quality.max(top.shadow_quality),
        projector_shadows: user.projector_shadows || top.projector_shadows,
        ssao: user.ssao.max(top.ssao),
        water_reflections: user.water_reflections.max(top.water_reflections),
        mirrors: user.mirrors.max(top.mirrors),
        reflection_probes: user.reflection_probes.max(top.reflection_probes),
        probe_count: user.probe_count.max(top.probe_count),
        anisotropy: user.anisotropy.max(top.anisotropy),
        ..user
    }
}

/// The photo is drawn at this many times its size, then reduced (a box
/// filter over whole pixels), while its larger side stays within
/// `snapshot::MAX_SIDE`: an 8K photo is drawn once, a 4K one at 8K.
pub fn supersample(size: (u32, u32)) -> u32 {
    if size.0.max(size.1) * 2 <= super::MAX_SIDE { 2 } else { 1 }
}

/// The longest wait for the textures in view to reach full resolution
/// before the photo is taken anyway.
pub const DETAIL_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

/// Raise `s`, returning what to restore.
pub fn boost(s: &mut Settings) -> Held {
    let values = Values::read(s);
    let shadows = s.shadows;
    crate::settings::autotune::Hold::rest(s);
    Values {
        // (the photo's is drawn over it: `light::drawn_order`)
        blend_order: values.blend_order,
        ..boosted(in_photo_order(values, s))
    }
    .write(s);
    Held {
        values,
        shadows,
        boosted: Values::read(s),
        boosted_shadows: s.shadows,
        adopted: BTreeSet::new(),
    }
}

/// `Settings::antialiasing` for MSAA 4x and 2x.
pub const MSAA_4X: u8 = 3;
pub const MSAA_2X: u8 = 2;

/// MSAA samples of an anti-aliasing setting (1: no multisampled targets).
pub fn samples(antialiasing: u8) -> u32 {
    match antialiasing {
        2 => 2,
        3 => 4,
        4 => 8,
        _ => 1,
    }
}

/// The steps of the boost, from the whole of it (step 0) to the user's own
/// values (the last), each one setting back one more thing: the MSAA
/// first (8x, 4x, 2x, then the user's own anti-aliasing), then the draw
/// distance (384, 256, 128 m, then the user's), then the shadows (level 3,
/// a quarter of level 4's atlas, then the user's), then everything else
/// (reflections, probes, details). Never below the user's own: a step that
/// would change nothing is left out. With the exact blend order the boost
/// keeps the user's anti-aliasing, so there are no MSAA steps at all: an
/// MSAA step would disable the exact pass it is meant to preserve (#4543).
pub fn ladder(user: Values) -> Vec<Values> {
    let boosted = boosted(user);
    let mut steps = vec![boosted];
    let mut then = |change: &dyn Fn(&mut Values)| {
        let mut v = *steps.last().expect("the ladder starts with the boost");
        change(&mut v);
        if Some(&v) != steps.last() {
            steps.push(v);
        }
    };
    if boosted.antialiasing != user.antialiasing {
        for aa in [MSAA_4X, MSAA_2X] {
            if samples(aa) > samples(user.antialiasing) {
                then(&|v| v.antialiasing = aa);
            }
        }
        then(&|v| v.antialiasing = user.antialiasing);
    }
    for d in [384.0, 256.0, 128.0] {
        if d > user.draw_distance {
            then(&|v| v.draw_distance = d);
        }
    }
    then(&|v| v.draw_distance = user.draw_distance);
    if user.shadow_quality < 3 {
        then(&|v| v.shadow_quality = 3);
    }
    then(&|v| v.shadow_quality = user.shadow_quality);
    then(&|v| *v = user);
    steps
}

const MB: u64 = 1 << 20;

/// Bytes of video memory per MSAA sample of a pixel: the multisampled HDR
/// colour (Rgba16Float, 8), depth (Depth32Float, 4) and G-buffer
/// (Rgba8Unorm, 4, with the screen-space reflections) of
/// `Renderer::make_targets`, with some room; also what a photo's pass
/// counts (`app::snapshot`).
pub const BYTES_PER_SAMPLE: u64 = 18;
/// What the G-buffer takes more per sample in 16 bits per channel
/// (Rgba16Unorm, 8: "Reflection precision", [`Screen::wide_normals`]).
const WIDE_NORMALS_BYTES_PER_SAMPLE: u64 = 4;

/// Bytes per square metre of ground a longer draw distance brings in
/// (geometry, the textures' share the budget lets through), from a grid
/// session in KB: the photo quality's 512 m grew the index arena from
/// 256 to 512 MB and the other buffers by about 50 MB, some 300 MB for
/// the 620,000 m² between 256 and 512 m.
const GROUND_BYTES_PER_M2: f64 = 512.0;

/// Bytes of one reflection probe (six faces of 128 x 128 Rgba16Float with
/// their levels, and its irradiance).
const PROBE_BYTES: u64 = 1_100_000;
// Only local captures use the four Depth32Float tiles (Renderer::make_probes).
const PROBE_SHADOW_BYTES: u64 = 16 * (aurora_render::probes::SHADOW_SIZE as u64).pow(2);

/// The window the boost draws in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Screen {
    pub pixels: u64,
    /// The most MSAA samples the GPU supports (the renderer takes no more).
    pub max_samples: u32,
    /// Bytes a pixel of the render targets takes now
    /// (`RenderStats::target_bytes_per_pixel`): what a step that changes
    /// the MSAA replaces ([`made_bytes`]).
    pub target_bytes: u64,
    /// The reflections, once on, keep their normals in 16 bits
    /// (`Settings::normals_high`).
    pub wide_normals: bool,
}

fn probe_slots(v: &Values) -> u32 {
    crate::scene::probes::request(v.reflection_probes, v.probe_count).1
}

/// MSAA samples the values `v`, in the photo's order, are drawn with: none
/// in the exact order, whatever their anti-aliasing ([`photo_order`]).
fn drawn_samples(v: &Values, screen: Screen) -> u32 {
    match v.blend_order {
        1..=crate::graphics_presets::BLEND_ORDER_FULL => 1,
        _ => samples(v.antialiasing).min(screen.max_samples.max(1)),
    }
}

/// Estimated video memory the settings `v` hold that grows with the boost.
fn held_bytes(v: &Values, screen: Screen) -> u64 {
    let px = screen.pixels as f64;
    let n = drawn_samples(v, screen);
    let msaa = if n > 1 {
        let wide = if v.ssr && screen.wide_normals {
            WIDE_NORMALS_BYTES_PER_SAMPLE
        } else {
            0
        };
        u64::from(n) * (BYTES_PER_SAMPLE + wide) * screen.pixels
    } else {
        0
    };
    // the atlas holds four tiles of the resolution, the merge's scratch a
    // quarter of one (Renderer::make_shadow_atlas, ShadowMerge), Depth32Float
    let res = u64::from(Settings::shadow_params_of(v.shadow_quality).0);
    let shadows = 17 * res * res;
    let ground = std::f64::consts::PI * f64::from(v.draw_distance).powi(2) * GROUND_BYTES_PER_M2;
    // HDR colour and depth at a fraction of the screen
    let reflection = |step: u8| (px * f64::from(Settings::reflection_scale(step)).powi(2) * 12.0) as u64;
    let slots = probe_slots(v);
    let probes = u64::from(slots) * PROBE_BYTES + if slots > 1 { PROBE_SHADOW_BYTES } else { 0 };
    msaa + shadows + ground as u64 + reflection(v.water_reflections) + reflection(v.mirrors) + probes
}

/// Estimated bytes the values `v` take beyond the user's own.
pub fn extra_bytes(user: &Values, v: &Values, screen: Screen) -> u64 {
    held_bytes(v, screen).saturating_sub(held_bytes(user, screen))
}

/// Bytes a change from `from` to `to` keeps alive beyond the new step's
/// own cost, for a frame or two: the frames in flight hold what the change
/// replaces until the GPU is done with them, while the new ones are in
/// already. Another MSAA replaces every render target (their measured
/// bytes a pixel now), the shadows their atlas, the reflections their
/// targets, the probes their slots. The ground grows as the scene loads,
/// and frees as it unloads, never at once.
pub fn made_bytes(from: &Values, to: &Values, screen: Screen) -> u64 {
    let px = screen.pixels as f64;
    let n = |v: &Values| drawn_samples(v, screen);
    let targets = if n(from) != n(to) { screen.pixels * screen.target_bytes } else { 0 };
    let shadows = if from.shadow_quality != to.shadow_quality {
        let res = u64::from(Settings::shadow_params_of(from.shadow_quality).0);
        17 * res * res
    } else {
        0
    };
    let reflection = |a: u8, b: u8| {
        if a == b {
            0
        } else {
            (px * f64::from(Settings::reflection_scale(a)).powi(2) * 12.0) as u64
        }
    };
    let old_slots = probe_slots(from);
    let new_slots = probe_slots(to);
    let probes = if old_slots != new_slots {
        // The atlas is reused when both sets include local probes.
        u64::from(old_slots) * PROBE_BYTES + if old_slots > 1 && new_slots == 1 { PROBE_SHADOW_BYTES } else { 0 }
    } else {
        0
    };
    targets + shadows + reflection(from.water_reflections, to.water_reflections) + reflection(from.mirrors, to.mirrors) + probes
}

/// Video memory as the driver tells it, and the textures' pressure step
/// (`scene::texture_budget`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Memory {
    pub budget: u64,
    pub usage: u64,
    pub pressure: u8,
}

/// What stays free under the budget: a tenth of it, at least 512 MB, as
/// for the geometry grown ahead (`aurora_render::gpu_alloc`), for the
/// photo's own passes and what the scene loads meanwhile; and up to a
/// tenth more as the textures are pressed: their budget gives the boost's
/// memory back from them, and the more they are already lowered, the less
/// the photo takes from them (at the top step they have nothing left).
pub fn margin(m: Memory) -> u64 {
    let tenth = m.budget / 10;
    tenth.max(512 * MB) + tenth * u64::from(m.pressure.min(MAX_PRESSURE)) / u64::from(MAX_PRESSURE)
}

/// Room a step up needs beyond its own estimate: the readings move by a
/// few hundred MB (textures arriving, the driver's budget), and a step
/// taken back at once would rebuild the render targets twice.
pub fn hysteresis(budget: u64) -> u64 {
    (budget / 20).max(256 * MB)
}

/// The step of [`ladder`] to draw with. `costs` are the steps' estimated
/// bytes beyond the user's own values, `made(from, to)` what a change of
/// step allocates while the old one lives ([`made_bytes`]); `current` the
/// step in use (its cost is in `usage` already; None: the boost is not on
/// yet).
///
/// Switched on, the first step that fits with its cost doubled, what it
/// makes anew and the [`hysteresis`]: the estimate leaves out the levels
/// of detail, the avatars drawn in full and the textures at full
/// resolution, which the readings show only once they are in. Then up one
/// step at a time when `may_raise`, with room for the next step's cost,
/// what it makes and the hysteresis; doubled for the whole boost (step 0),
/// which loads the textures in view at full resolution. Down at once, as
/// far as needed. The whole boost at once was taken from the estimate alone
/// and lost the GPU on Agni (2026-11-02, RTX 5070: 6,436 MB taken of
/// 9,025, MSAA 8x and the full-resolution textures brought 2.2 GB in a
/// second for 1.6 GB estimated, and the step down to 4x made its targets
/// while the 8x ones were still alive). Without figures from the driver,
/// the whole boost, as before.
pub fn choose(memory: Option<Memory>, costs: &[u64], made: impl Fn(usize, usize) -> u64, current: Option<usize>, may_raise: bool) -> usize {
    let Some(m) = memory else {
        return 0;
    };
    let last = costs.len().saturating_sub(1);
    let current = current.map(|c| c.min(last));
    let held = current.map_or(0, |c| costs[c]);
    // what the user's own settings hold, and the room above it
    let base = m.usage.saturating_sub(held);
    let room = m.budget.saturating_sub(margin(m)).saturating_sub(base);
    let fits = |i: usize| costs[i] <= room;
    let need = |from: usize, to: usize, unseen: bool| {
        let cost = if unseen || to == 0 {
            costs[to].saturating_mul(2)
        } else {
            costs[to]
        };
        cost + made(from, to) + hysteresis(m.budget)
    };
    match current {
        None => (0..last).find(|&i| need(last, i, true) <= room).unwrap_or(last),
        Some(c) if !fits(c) => (c..=last).find(|&i| fits(i)).unwrap_or(last),
        Some(c) if may_raise && c > 0 && need(c, c - 1, false) <= room => c - 1,
        Some(c) => c,
    }
}

/// The photo quality's step for the video memory of the moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    /// Of [`ladder`]: 0 the whole boost.
    pub step: usize,
    pub steps: usize,
    pub values: Values,
    /// Its estimated bytes beyond the user's own values.
    pub extra: u64,
}

impl Plan {
    /// The boost is held back for the memory.
    pub fn reduced(&self) -> bool {
        self.step > 0
    }
}

/// What the readings of the video memory hold of the values `asked` of the
/// renderer: all of it once it draws them (`ready`, `Renderer::photo_ready`),
/// no multisampled target before. Their pipelines take seconds the first
/// time, and the targets are made after them.
pub fn drawn_yet(asked: Values, ready: bool) -> Values {
    Values {
        antialiasing: if ready { asked.antialiasing } else { 0 },
        ..asked
    }
}

/// The step for another order of the transparent surfaces, chosen while the
/// boost is on. Its [`ladder`] is another one, so the number of the step in
/// use names nothing there: each step is measured against what is drawn
/// `now` (in the order before, [`in_order`], [`drawn_yet`]), which the
/// readings hold.
///
/// The first step that takes no more than that and fits (with the targets it
/// makes for more MSAA samples), or whose addition fits as a turn-on's does
/// ([`choose`]: doubled, with what it makes anew and the [`hysteresis`]). The
/// whole boost from a lowered one (not `whole`) needs all its room again: it
/// loads the textures in view at full resolution. The exact order's boost
/// holds no multisampled target: switched to the sorted one, MSAA 8x would
/// come in unmeasured otherwise.
pub fn replan(memory: Option<Memory>, user: Values, now: Values, screen: Screen, whole: bool) -> Plan {
    let steps = ladder(user);
    let last = steps.len() - 1;
    let fits = |m: Memory, i: usize| {
        let ceiling = m.budget.saturating_sub(margin(m));
        let (held, to, own) = (held_bytes(&now, screen), held_bytes(&steps[i], screen), held_bytes(&user, screen));
        let (base, more) = if i == 0 && !whole {
            ((m.usage + own).saturating_sub(held), to.saturating_sub(own))
        } else if to <= held {
            let more_samples = drawn_samples(&steps[i], screen) > drawn_samples(&now, screen);
            let made = if more_samples { made_bytes(&now, &steps[i], screen) } else { 0 };
            return (m.usage + to + made).saturating_sub(held) <= ceiling;
        } else {
            (m.usage, to - held)
        };
        let need = more.saturating_mul(2) + made_bytes(&now, &steps[i], screen) + hysteresis(m.budget);
        base + need <= ceiling
    };
    let step = memory.map_or(0, |m| (0..last).find(|&i| fits(m, i)).unwrap_or(last));
    Plan {
        step,
        steps: steps.len(),
        values: steps[step],
        extra: extra_bytes(&user, &steps[step], screen),
    }
}

/// [`choose`] over the [`ladder`] of the user's values on this screen.
pub fn plan(memory: Option<Memory>, user: Values, screen: Screen, current: Option<usize>, may_raise: bool) -> Plan {
    let steps = ladder(user);
    let costs: Vec<u64> = steps.iter().map(|v| extra_bytes(&user, v, screen)).collect();
    let made = |from: usize, to: usize| made_bytes(&steps[from], &steps[to], screen);
    let step = choose(memory, &costs, made, current, may_raise);
    Plan {
        step,
        steps: steps.len(),
        values: steps[step],
        extra: costs[step],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The photo window's settings with the photo in the Standard order.
    fn sorted_photo() -> crate::snapshot::Settings {
        crate::snapshot::Settings {
            blend_order: BlendMethod::Standard,
            ..Default::default()
        }
    }

    #[test]
    fn the_boost_raises_without_lowering_and_restores_exactly() {
        let mut s = Settings {
            draw_distance: 64.0,
            lod_factor: 4.0,
            shadow_quality: 0,
            shadows: false,
            antialiasing: 3,
            // the photo in the sorted order: MSAA 8x
            snapshot: sorted_photo(),
            max_complexity: 80_000,
            ..Settings::default()
        };
        let before = s.clone();
        let held = boost(&mut s);
        assert_eq!((s.draw_distance, s.lod_factor, s.max_avatars), (512.0, 4.0, 100));
        assert_eq!((s.shadow_quality, s.water_reflections, s.mirrors), (4, 4, 4));
        assert!(s.shadows);
        // no complexity limit during the photo, MSAA 8x
        assert_eq!((s.antialiasing, s.max_complexity), (MSAA_8X, 0));
        held.restore(&mut s);
        assert_eq!(Values::read(&s), Values::read(&before));
        assert_eq!(s.shadows, before.shadows);
    }

    #[test]
    fn the_photo_has_its_own_order_exact_by_default() {
        use BlendMethod::{Exact, Standard, Stochastic};
        assert_eq!(crate::snapshot::Settings::default().blend_order, Exact);
        let order = |method, user| photo_order(method, user, true);
        // Standard or Stochastic in Preferences: the exact order at its
        // finest; a precision chosen there stays
        assert_eq!(order(Exact, (0, SMAA)), (4, SMAA));
        assert_eq!(order(Exact, (5, SMAA)), (4, SMAA));
        assert_eq!(order(Exact, (2, SMAA)), (2, SMAA));
        // the exact order is never drawn under MSAA, every other
        // anti-aliasing is the user's
        for msaa in [MSAA_2X, MSAA_4X, MSAA_8X] {
            assert_eq!(order(Exact, (4, msaa)), (4, SMAA));
        }
        for other in [0, 1, 5, 6, 7] {
            assert_eq!(order(Exact, (4, other)), (4, other));
        }
        // the sorted order is, whatever Preferences say
        assert_eq!(order(Standard, (4, MSAA_4X)), (0, MSAA_4X));
        assert_eq!(order(Standard, (5, MSAA_4X)), (0, MSAA_4X));
        // the stochastic one would show in the viewfinder and not in the
        // photo: never the photo's
        assert_eq!(order(Stochastic, (5, MSAA_4X)), (4, SMAA));
        // a card that cannot draw the exact order sorts: MSAA is not lost
        assert_eq!(photo_order(Exact, (4, MSAA_4X), false), (0, MSAA_4X));
        assert_eq!(photo_order(Stochastic, (4, MSAA_4X), false), (0, MSAA_4X));
    }

    /// The boost takes MSAA 8x or not after the photo's order, which never
    /// reaches Preferences'.
    #[test]
    fn the_boost_follows_the_photos_order_and_leaves_preferences_theirs() {
        let own = Settings {
            antialiasing: MSAA_4X,
            blend_order: 0,
            ..Settings::default()
        };
        let mut s = own.clone();
        let mut held = boost(&mut s);
        let drawn = |s: &Settings| crate::snapshot::light::drawn_order(s, true);
        assert_eq!((s.antialiasing, s.blend_order), (MSAA_4X, 0), "exact: MSAA not raised");
        assert_eq!(drawn(&s), (4, SMAA));
        for (method, antialiasing, shown) in [
            (BlendMethod::Standard, MSAA_8X, (0, MSAA_8X)),
            (BlendMethod::Exact, MSAA_4X, (4, SMAA)),
        ] {
            s.snapshot.blend_order = method;
            let p = plan(None, held.photo(&s), screen(1920, 1080), Some(0), false);
            held.retarget(&mut s, p.values);
            assert_eq!((s.antialiasing, s.blend_order), (antialiasing, 0), "{method:?}");
            assert_eq!(drawn(&s), shown, "{method:?}");
            // no memory for the boost: the last step is the user's own
            let steps = ladder(held.photo(&s));
            assert_eq!(steps[steps.len() - 1].antialiasing, MSAA_4X, "{method:?}");
        }
        held.restore(&mut s);
        assert_eq!(Values::read(&s), Values::read(&own));
    }

    /// Another order chosen while the boost is on: what it adds to the
    /// memory is checked before it is drawn, as at a turn-on.
    #[test]
    fn another_order_under_the_boost_stays_within_the_memory() {
        let own = |blend_order, antialiasing| Values {
            antialiasing,
            blend_order,
            ..user()
        };
        let (exact, sorted) = (own(4, MSAA_4X), own(0, MSAA_4X));
        let screen = screen(3840, 2160);
        // the whole boost in the exact order, drawn without MSAA
        let whole = ladder(exact)[0];
        let ceiling = |m: Option<Memory>| m.map_or(0, |m| m.budget - margin(m));
        // what a plan would bring the readings to
        let after = |m: Option<Memory>, now: &Values, p: &Plan| {
            (m.map_or(0, |m| m.usage) + held_bytes(&p.values, screen)).saturating_sub(held_bytes(now, screen))
        };
        // 600 MB left: MSAA 8x at 4K takes 1.1 GB
        let tight = memory(8_000, 6_600, 0);
        let p = replan(tight, sorted, whole, screen, true);
        assert!(p.values.antialiasing != MSAA_8X, "{p:?}");
        assert!(after(tight, &whole, &p) <= ceiling(tight), "{p:?}");
        // room to spare: the whole boost, MSAA 8x included
        let p = replan(memory(24_000, 6_600, 0), sorted, whole, screen, true);
        assert_eq!((p.step, p.values.antialiasing), (0, MSAA_8X));
        // lowered to 128 m in the exact order: the same number is a step of
        // 512 m in the sorted one
        let steps = ladder(own(4, SMAA));
        let low = steps.iter().position(|v| v.draw_distance == 128.0).expect("128 m");
        assert_eq!(ladder(own(0, SMAA))[low].draw_distance, 512.0);
        let full = memory(8_000, 7_190, 0);
        let p = replan(full, own(0, SMAA), steps[low], screen, false);
        assert!(p.values.draw_distance <= 128.0, "{p:?}");
        assert!(after(full, &steps[low], &p) <= ceiling(full), "{p:?}");
        // back to the exact order: it holds less, nothing else is lowered
        let p = replan(tight, exact, ladder(sorted)[0], screen, true);
        assert_eq!(p.step, 0, "{p:?}");
        // but the whole boost, from a lowered one, needs its room: it also
        // loads the textures in full
        let p = replan(full, exact, ladder(sorted)[1], screen, false);
        assert!(p.reduced(), "{p:?}");
        // far over the room, more than the MSAA gives back: down to their own
        // at once, though the steps above take no more than what is drawn
        let over = memory(8_000, 9_000, 0);
        let p = replan(over, exact, ladder(sorted)[1], screen, false);
        assert_eq!(p.step, p.steps - 1, "{p:?}");
        // more samples make new targets while the old ones still live, even
        // for a step that ends up taking less
        let light = own(0, MSAA_2X);
        let p = replan(memory(8_000, 7_150, 0), light, ladder(own(4, MSAA_2X))[1], screen, false);
        assert_eq!(p.step, p.steps - 1, "{p:?}");
        // MSAA 8x asked but not drawn yet (its pipelines still to come) is
        // not in the readings: the way back to the exact order gives back
        // nothing
        let asked = ladder(sorted)[0];
        let near = memory(8_000, 7_300, 0);
        let p = replan(near, exact, drawn_yet(asked, false), screen, true);
        assert!(p.reduced() && after(near, &drawn_yet(asked, false), &p) <= ceiling(near), "{p:?}");
        assert_eq!(replan(near, exact, drawn_yet(asked, true), screen, true).step, 0);
        // without figures from the driver: the whole boost, as at a turn-on
        assert_eq!(replan(None, sorted, whole, screen, true).step, 0);
    }

    #[test]
    fn a_setting_changed_during_the_boost_becomes_the_users() {
        let mut s = Settings {
            draw_distance: 96.0,
            shadow_quality: 1,
            antialiasing: 3,
            ..Settings::default()
        };
        let mut held = boost(&mut s);
        // the user lowers the draw distance and changes the anti-aliasing
        s.draw_distance = 128.0;
        s.antialiasing = 6;
        held.sync(&s);
        // a second sync with nothing new changes nothing
        held.sync(&s);
        // their values stay while the boost lasts, the others stay raised
        assert_eq!((s.draw_distance, s.shadow_quality), (128.0, 4));
        held.restore(&mut s);
        // and are theirs afterwards; the untouched ones come back
        assert_eq!((s.draw_distance, s.antialiasing, s.shadow_quality), (128.0, 6, 1));
    }

    /// Every setting of the photo quality's set that a Preferences row (or
    /// a Phototools one) can change while the boost is on becomes the
    /// user's: kept when the boost ends.
    #[test]
    fn every_value_changed_during_the_boost_becomes_the_users() {
        let changes: Vec<(&str, Box<dyn Fn(&mut Settings)>)> = vec![
            ("draw_distance", Box::new(|s| s.draw_distance = 640.0)),
            ("lod_factor", Box::new(|s| s.lod_factor = 5.0)),
            ("tree_lod_factor", Box::new(|s| s.tree_lod_factor = 0.25)),
            ("max_avatars", Box::new(|s| s.max_avatars = 7)),
            ("max_particles", Box::new(|s| s.max_particles += 1)),
            (
                "projector_shadow_limit",
                Box::new(|s| s.projector_shadow_limit = if s.projector_shadow_limit == 3 { 2 } else { 3 }),
            ),
            ("ssao", Box::new(|s| s.ssao = if s.ssao == 1 { 0 } else { 1 })),
            ("ao_method", Box::new(|s| s.ao_method ^= 1)),
            ("gtao_quality", Box::new(|s| s.gtao_quality = (s.gtao_quality + 1) % 4)),
            ("blend_order", Box::new(|s| s.blend_order = if s.blend_order == 1 { 2 } else { 1 })),
            ("anisotropy", Box::new(|s| s.anisotropy = if s.anisotropy == 4 { 2 } else { 4 })),
            ("sharpen", Box::new(|s| s.sharpen += 0.1)),
            ("avatar_physics_detail", Box::new(|s| s.avatar_physics_detail -= 0.25)),
            ("hdr_emissive", Box::new(|s| s.hdr_emissive = !s.hdr_emissive)),
            ("pbr_enabled", Box::new(|s| s.pbr_enabled = !s.pbr_enabled)),
            ("local_light_count", Box::new(|s| s.local_light_count -= 1)),
        ];
        for (name, change) in changes {
            let mut s = Settings::default();
            let mut held = boost(&mut s);
            let mut changed = s.clone();
            change(&mut changed);
            assert_ne!(Values::read(&changed), Values::read(&s), "{name}: the change must differ");
            s = changed;
            let mine = Values::read(&s);
            held.sync(&s);
            held.restore(&mut s);
            let after = Values::read(&s);
            // the boost's own values do not come back over the user's
            let now_equal = match name {
                "draw_distance" => after.draw_distance == mine.draw_distance,
                "lod_factor" => after.lod_factor == mine.lod_factor,
                "tree_lod_factor" => after.tree_lod_factor == mine.tree_lod_factor,
                "max_avatars" => after.max_avatars == mine.max_avatars,
                "max_particles" => after.max_particles == mine.max_particles,
                "projector_shadow_limit" => after.projector_shadow_limit == mine.projector_shadow_limit,
                "ssao" => after.ssao == mine.ssao,
                "ao_method" => after.ao_method == mine.ao_method,
                "gtao_quality" => after.gtao_quality == mine.gtao_quality,
                "blend_order" => after.blend_order == mine.blend_order,
                "anisotropy" => after.anisotropy == mine.anisotropy,
                "sharpen" => after.sharpen == mine.sharpen,
                "avatar_physics_detail" => after.avatar_physics_detail == mine.avatar_physics_detail,
                "hdr_emissive" => after.hdr_emissive == mine.hdr_emissive,
                "pbr_enabled" => after.pbr_enabled == mine.pbr_enabled,
                "local_light_count" => after.local_light_count == mine.local_light_count,
                _ => unreachable!(),
            };
            assert!(now_equal, "{name} was not kept when the boost ended");
        }
    }

    #[test]
    fn photos_up_to_4k_are_drawn_at_twice_their_size() {
        assert_eq!(supersample((3840, 2160)), 2);
        assert_eq!(supersample((1600, 900)), 2);
        assert_eq!(supersample((5120, 2880)), 1);
        assert_eq!(supersample((7680, 4320)), 1);
        // a typed size goes further, not what is drawn for a smaller one
        assert_eq!(supersample((3842, 2160)), 1);
        assert_eq!(supersample((15_360, 8_640)), 1);
    }

    const MB: u64 = 1 << 20;

    fn screen(w: u64, h: u64) -> Screen {
        // the targets measured on Agni without MSAA (2026-11-02)
        Screen {
            pixels: w * h,
            max_samples: 8,
            target_bytes: 87,
            wide_normals: false,
        }
    }

    fn memory(budget_mb: u64, usage_mb: u64, pressure: u8) -> Option<Memory> {
        Some(Memory {
            budget: budget_mb * MB,
            usage: usage_mb * MB,
            pressure,
        })
    }

    fn user() -> Values {
        Values::read(&Settings::default())
    }

    #[test]
    fn the_ladder_lowers_one_thing_at_a_time_down_to_the_users_own() {
        // the default user: the exact blend order (4) with SMAA, so the
        // boost keeps their anti-aliasing and the ladder has no MSAA steps
        let user = user();
        assert_eq!((user.blend_order, user.antialiasing), (4, 6));
        let steps = ladder(user);
        assert_eq!(steps[0], boosted(user));
        assert_eq!(*steps.last().expect("steps"), user);
        assert!(steps.iter().all(|v| v.antialiasing == user.antialiasing));
        // 512, 384, 256, 128, 96 m; shadows 4, 3 (the user's); then the rest
        let dd: Vec<f32> = steps.iter().map(|v| v.draw_distance).collect();
        assert_eq!(&dd[..5], &[512.0, 384.0, 256.0, 128.0, 96.0]);
        assert_eq!(steps[5].shadow_quality, 3);
        assert_eq!(steps.len(), 7);
        // never below the user's own
        for v in &steps {
            assert!(v.draw_distance >= user.draw_distance && v.shadow_quality >= user.shadow_quality);
        }
        // a user already at MSAA 4x and 256 m: no step under those
        let mine = Values {
            antialiasing: MSAA_4X,
            draw_distance: 256.0,
            shadow_quality: 1,
            ..user
        };
        let steps = ladder(mine);
        let aa: Vec<u8> = steps.iter().map(|v| v.antialiasing).collect();
        assert!(!aa.contains(&MSAA_2X));
        assert!(steps.iter().all(|v| v.draw_distance >= 256.0 && v.antialiasing >= MSAA_4X));
        let shadows: Vec<u8> = steps.iter().map(|v| v.shadow_quality).collect();
        assert!(shadows.contains(&3) && shadows.ends_with(&[1]));
    }

    /// #4543: the exact blend order (1 to 4) keeps the user's
    /// anti-aliasing through the boost and every ladder step; MSAA is
    /// forced only for the sorted order (0) and the stochastic one (5),
    /// which are drawn under MSAA.
    #[test]
    fn the_boost_forces_msaa_only_without_the_exact_order() {
        for blend_order in 1..=4 {
            for antialiasing in [0, 1, MSAA_2X, MSAA_4X, 5, 6] {
                let user = Values {
                    blend_order,
                    antialiasing,
                    ..user()
                };
                assert_eq!(
                    boosted(user).antialiasing,
                    antialiasing,
                    "exact {blend_order} with AA {antialiasing}"
                );
                let steps = ladder(user);
                assert_eq!(steps[0], boosted(user));
                assert!(
                    steps.iter().all(|v| v.antialiasing == antialiasing),
                    "exact {blend_order} with AA {antialiasing}: MSAA step in {steps:?}"
                );
                assert_eq!(*steps.last().expect("steps"), user);
            }
        }
        for blend_order in [0, 5] {
            let user = Values {
                blend_order,
                antialiasing: 6,
                ..user()
            };
            assert_eq!(boosted(user).antialiasing, MSAA_8X, "order {blend_order}");
            let aa: Vec<u8> = ladder(user).iter().map(|v| v.antialiasing).collect();
            assert_eq!(&aa[..4], &[MSAA_8X, MSAA_4X, MSAA_2X, 6], "order {blend_order}");
        }
    }

    /// The memory plan (`photo_quality_fit` in `app/snapshot.rs`) retargets
    /// through `ladder(held.photo(&s))`: with the exact order, a lowered step
    /// must not re-force MSAA 8x over the user's anti-aliasing.
    #[test]
    fn a_retargeted_step_keeps_the_exact_orders_anti_aliasing() {
        let mut s = Settings {
            draw_distance: 96.0,
            shadow_quality: 2,
            antialiasing: 6,
            blend_order: 4,
            ..Settings::default()
        };
        let mut held = boost(&mut s);
        assert_eq!((s.antialiasing, s.blend_order), (6, 4));
        let steps = ladder(held.photo(&s));
        // every step, whole boost and lowered alike, keeps the user's AA
        for step in &steps {
            held.retarget(&mut s, *step);
            assert_eq!((s.antialiasing, s.blend_order), (6, 4), "step {step:?}");
        }
        // and the plan over the same user never proposes MSAA 8x either
        for memory in [memory(23_370, 9_000, 0), memory(5_280, 4_431, 6), None] {
            let p = plan(memory, held.photo(&s), screen(2560, 1368), None, false);
            assert_eq!(p.values.antialiasing, 6, "plan {p:?}");
            assert_eq!(p.values.blend_order, 4);
        }
        held.restore(&mut s);
        assert_eq!((s.antialiasing, s.blend_order), (6, 4));
    }

    #[test]
    fn a_photo_counts_the_local_probe_atlas_only_when_it_is_replaced() {
        let off = Values {
            reflection_probes: 0,
            probe_count: 8,
            ..user()
        };
        let local = Values {
            reflection_probes: 1,
            ..off
        };
        let full = Values {
            reflection_probes: 3,
            ..off
        };
        let s = screen(1340, 963);
        assert_eq!(made_bytes(&local, &full, s), 0);
        if crate::scene::probes::level_override().is_some() {
            assert_eq!(extra_bytes(&off, &local, s), 0);
            assert_eq!(made_bytes(&local, &off, s), 0);
        } else {
            assert_eq!(extra_bytes(&off, &local, s), 7 * PROBE_BYTES + PROBE_SHADOW_BYTES);
            assert_eq!(made_bytes(&off, &local, s), PROBE_BYTES);
            assert_eq!(made_bytes(&local, &off, s), 8 * PROBE_BYTES + PROBE_SHADOW_BYTES);
        }
    }

    #[test]
    fn the_estimates_follow_the_render_targets() {
        let exact = user();
        let user = Values { blend_order: 0, ..exact };
        let s = screen(3440, 1369);
        let only_msaa = |aa| extra_bytes(&user, &Values { antialiasing: aa, ..user }, s);
        // the exact order has no multisampled target, whatever is chosen
        let under_exact = Values {
            antialiasing: MSAA_8X,
            ..exact
        };
        assert_eq!(extra_bytes(&exact, &under_exact, s), 0);
        // 8 samples of 18 bytes over 4.7 Mpx: 678 MB; 4x half, 2x a quarter
        assert_eq!(only_msaa(MSAA_8X), 8 * 18 * 3440 * 1369);
        assert_eq!(only_msaa(MSAA_4X), only_msaa(MSAA_8X) / 2);
        assert_eq!(only_msaa(user.antialiasing), 0);
        // the reflections' normals in 16 bits: 4 bytes more per sample,
        // with the screen-space reflections only
        let wide = Screen { wide_normals: true, ..s };
        let msaa_8x = |ssr| {
            let user = Values { ssr, ..user };
            let boosted = Values {
                antialiasing: MSAA_8X,
                ..user
            };
            extra_bytes(&user, &boosted, wide)
        };
        assert_eq!(msaa_8x(true), 8 * 22 * 3440 * 1369);
        assert_eq!(msaa_8x(false), only_msaa(MSAA_8X));
        // a GPU with 4 samples at most
        let four = Screen { max_samples: 4, ..s };
        assert_eq!(
            extra_bytes(
                &user,
                &Values {
                    antialiasing: MSAA_8X,
                    ..user
                },
                four
            ),
            only_msaa(MSAA_4X)
        );
        // shadows 4 over 3: an atlas four times larger
        let shadows = extra_bytes(&user, &Values { shadow_quality: 4, ..user }, s);
        assert_eq!(shadows, 17 * (4096 * 4096 - 2048 * 2048));
        // 512 m over 96 m: about 400 MB of ground
        let ground = extra_bytes(
            &user,
            &Values {
                draw_distance: 512.0,
                ..user
            },
            s,
        ) / MB;
        assert!((380..430).contains(&ground), "{ground} MB");
        // the whole boost there: about 1.4 GB (the sorted order, so the
        // boost includes MSAA 8x; the exact order keeps the user's AA)
        let standard = Values { blend_order: 0, ..user };
        let all = extra_bytes(&standard, &boosted(standard), s) / MB;
        assert!((1300..1550).contains(&all), "{all} MB");
    }

    #[test]
    fn memory_to_spare_keeps_the_whole_boost() {
        // a 24 GB card in a busy region, or one with no figures from the driver
        let p = plan(memory(23_370, 9_000, 0), user(), screen(2560, 1368), None, false);
        assert_eq!(p.step, 0);
        assert!(!p.reduced());
        assert_eq!(p.values, boosted(user()));
        assert_eq!(plan(None, user(), screen(7680, 4320), None, false).step, 0);
        // under pressure there, the textures cycling with the full resolution
        let p = plan(memory(22_233, 19_500, 1), user(), screen(2560, 1368), Some(0), false);
        assert_eq!(p.step, 0);
    }

    #[test]
    fn the_reports_cases_fall_back_to_the_users_own() {
        let user = user();
        // #1374's report: 4,431 MB of a budget fallen to 5,280, pressure 6
        let p = plan(memory(5_280, 4_431, 6), user, screen(3440, 1369), None, false);
        assert_eq!(p.step, p.steps - 1);
        assert_eq!((p.values, p.extra), (user, 0));
        // #1374: already over the budget
        let p = plan(memory(10_312, 10_415, 7), user, screen(1920, 1080), None, false);
        assert_eq!(p.values, user);
        // the same card earlier, budget still 7,249 MB and the textures
        // fine: 724 MB of room, not enough for a step with its estimate
        // doubled at once; it climbs to part of the boost, the MSAA first
        let (m, s) = (memory(7_249, 5_800, 0), screen(3440, 1369));
        let mut step = plan(m, user, s, None, false).step;
        for _ in 0..10 {
            let held = plan(m, user, s, Some(step), false).extra;
            let reading = memory(7_249, 5_800 + (held >> 20), 0);
            let next = plan(reading, user, s, Some(step), true).step;
            if next == step {
                break;
            }
            step = next;
        }
        let p = plan(m, user, s, Some(step), false);
        assert!(p.reduced() && p.step < p.steps - 1, "{p:?}");
        assert!(p.values.antialiasing != MSAA_8X);
        assert!(p.extra <= 7_249 * MB - margin(m.expect("m")) - 5_800 * MB);
    }

    #[test]
    fn a_step_down_is_at_once_a_step_up_waits_for_room_to_spare() {
        let costs = [1_000 * MB, 700 * MB, 500 * MB, 200 * MB, 0];
        // an 8 GB budget: 819 MB of margin, 410 MB of hysteresis
        let budget = 8_192 * MB;
        let reading = |usage: u64, pressure: u8| Some(Memory { budget, usage, pressure });
        let margin0 = margin(Memory {
            budget,
            usage: 0,
            pressure: 0,
        });
        // the usage that leaves `room` MB above the user's own settings,
        // with `held` bytes of the boost in it
        let usage = |room: u64, held: u64| budget - margin0 - room * MB + held;
        // (no render target made anew between these steps)
        let none = |_: usize, _: usize| 0;
        // the boost on at step 0 with its 1,000 MB, the budget shrinks:
        // straight to the step that fits
        assert_eq!(choose(reading(usage(250, costs[0]), 0), &costs, none, Some(0), true), 3);
        // held at step 3: 500 MB would fit in 600, not with the hysteresis
        assert_eq!(choose(reading(usage(600, costs[3]), 0), &costs, none, Some(3), true), 3);
        // with room to spare: one step up, and only when allowed
        assert_eq!(choose(reading(usage(1_000, costs[3]), 0), &costs, none, Some(3), true), 2);
        assert_eq!(choose(reading(usage(1_000, costs[3]), 0), &costs, none, Some(3), false), 3);
        // the same room read again once that step holds its 500 MB: it stays
        assert_eq!(choose(reading(usage(1_000, costs[2]), 0), &costs, none, Some(2), true), 2);
        // readings between the two never move it either way
        for room in [500, 600, 700, 800, 900] {
            assert_eq!(choose(reading(usage(room, costs[3]), 0), &costs, none, Some(3), true), 3, "{room}");
        }
        // the textures pressed hard: more margin, a step down
        assert_eq!(choose(reading(usage(250, costs[3]), 7), &costs, none, Some(3), true), 4);
        // over the budget: the last step
        assert_eq!(choose(reading(budget + 500 * MB, 0), &costs, none, None, false), 4);
        // into the whole boost (step 0) the cost counts twice: 1,000 MB
        // would fit in 1,500 with the hysteresis, 2,000 does not
        assert_eq!(choose(reading(usage(1_500, costs[1]), 0), &costs, none, Some(1), true), 1);
        assert_eq!(choose(reading(usage(2_500, costs[1]), 0), &costs, none, Some(1), true), 0);
        // what a step makes anew needs room too
        let made = |_: usize, to: usize| if to == 2 { 400 * MB } else { 0 };
        assert_eq!(choose(reading(usage(1_000, costs[3]), 0), &costs, made, Some(3), true), 3);
        assert_eq!(choose(reading(usage(1_400, costs[3]), 0), &costs, made, Some(3), true), 2);
    }

    #[test]
    fn the_agni_case_climbs_from_the_users_settings_instead_of_jumping() {
        // 2026-11-02, RTX 5070 at 3840 x 2054: 6,436 MB taken of 9,025, the
        // textures fine; the user's own settings without MSAA
        let user = user();
        let s = screen(3840, 2054);
        let m = memory(9_025, 6_436, 0);
        let p = plan(m, user, s, None, false);
        assert!(p.step > 0, "the whole boost at once lost the GPU there: {p:?}");
        assert_ne!(p.values.antialiasing, MSAA_8X);
        // then a step at a time, never two, while the readings (the user's
        // own 6,436 MB and the step's estimate) leave room
        let reading = |usage: u64| {
            Some(Memory {
                budget: 9_025 * MB,
                usage,
                pressure: 0,
            })
        };
        let mut step = p.step;
        for _ in 0..p.steps {
            let held = plan(m, user, s, Some(step), false).extra;
            let next = plan(reading(6_436 * MB + held), user, s, Some(step), true).step;
            assert!(next + 1 >= step, "{step} -> {next}");
            if next == step {
                break;
            }
            step = next;
        }
        // where it settles, the step fits under the budget with its margin,
        // and the whole boost is not reached on this card
        assert!(step > 0);
        let usage = 6_436 * MB + plan(m, user, s, Some(step), false).extra;
        assert!(usage <= 9_025 * MB - margin(reading(usage).expect("a reading")), "{step}");
    }

    #[test]
    fn a_lowered_step_keeps_what_the_user_changed() {
        let mut s = Settings {
            draw_distance: 96.0,
            shadow_quality: 2,
            shadows: true,
            antialiasing: 6,
            ..Settings::default()
        };
        let before = s.clone();
        let mut held = boost(&mut s);
        // the user picks MSAA 4x in Preferences meanwhile
        s.antialiasing = MSAA_4X;
        held.sync(&s);
        // the memory lowers the boost to its last step
        let steps = ladder(held.photo(&s));
        held.retarget(&mut s, *steps.last().expect("steps"));
        assert_eq!((s.draw_distance, s.shadow_quality, s.antialiasing), (96.0, 2, MSAA_4X));
        assert!(s.shadows);
        // a sync after the step adopts nothing: the boost's own move
        held.sync(&s);
        // back up to the whole boost: the user's choice still stands
        held.retarget(&mut s, steps[0]);
        assert_eq!((s.draw_distance, s.shadow_quality, s.antialiasing), (512.0, 4, MSAA_4X));
        held.restore(&mut s);
        assert_eq!((s.draw_distance, s.shadow_quality, s.antialiasing), (96.0, 2, MSAA_4X));
        assert_eq!(s.lod_factor, before.lod_factor);
        // a user without shadows gets them back off at their own level
        let mut s = Settings {
            shadow_quality: 2,
            shadows: false,
            ..Settings::default()
        };
        let mut held = boost(&mut s);
        assert!(s.shadows);
        let own = held.photo(&s);
        held.retarget(&mut s, own);
        assert!(!s.shadows);
    }

    /// The photo's order switched while the boost is on changes what the
    /// boost must do with the anti-aliasing, even at the same step: sorted to
    /// exact restores the user's anti-aliasing, exact to sorted forces
    /// MSAA 8x. `photo_quality_fit` retargets at the same step for this. The
    /// order chosen in Preferences changes nothing of it.
    #[test]
    fn a_blend_order_change_at_the_same_step_reconciles_the_anti_aliasing() {
        let mut s = Settings {
            antialiasing: 6,
            blend_order: 0,
            snapshot: sorted_photo(),
            ..Settings::default()
        };
        let mut held = boost(&mut s);
        assert_eq!(s.antialiasing, MSAA_8X, "sorted: MSAA 8x");
        s.snapshot.blend_order = BlendMethod::Exact;
        s.blend_order = 1;
        held.sync(&s);
        let step_plan = plan(None, held.photo(&s), screen(1920, 1080), Some(0), false);
        assert_eq!(step_plan.step, 0);
        held.retarget(&mut s, step_plan.values);
        assert_eq!((s.blend_order, s.antialiasing), (1, 6), "exact: the user's anti-aliasing back");
        s.snapshot.blend_order = BlendMethod::Standard;
        s.blend_order = 0;
        held.sync(&s);
        let step_plan = plan(None, held.photo(&s), screen(1920, 1080), Some(0), false);
        assert_eq!(step_plan.step, 0);
        held.retarget(&mut s, step_plan.values);
        assert_eq!((s.blend_order, s.antialiasing), (0, MSAA_8X), "sorted: MSAA 8x again");
    }

    #[test]
    fn a_boosted_profile_saves_the_users_values() {
        let mut s = Settings {
            draw_distance: 96.0,
            ..Settings::default()
        };
        s.photo_held = Some(boost(&mut s));
        assert_eq!(s.draw_distance, 512.0);
        let saved = s.to_saved();
        assert_eq!(saved.draw_distance, 96.0);
        assert_eq!(saved.photo_held, None);
        // and the held values never reach the file
        let json = serde_json::to_string(&s).expect("serialize");
        assert!(!json.contains("photo_held"));
    }
}
