// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llprimitive/llprimitive.cpp, newview/llfloater360capture.cpp,
//   newview/llfloater360capture.h, newview/llviewerobject.cpp,
//   newview/llviewerobject.h, newview/llvovolume.cpp, newview/llvovolume.h,
//   newview/pipeline.cpp
//     Copyright (C) 2010-2011, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Local lights of a frame: the prim lights around the camera, as
//! LLPipeline::calcNearbyLights and renderDeferredLighting collect them
//! (indra/newview/pipeline.cpp, originally LGPL 2.1, Linden Research). A
//! light with a light texture is a projector (LLVOVolume::isLightSpotlight):
//! it lights the frustum that leaves its prim, through that texture. Shadow
//! slots follow LLPipeline::generateSunShadow (mShadowSpotLight /
//! mTargetShadowSpotLight), extended to an adjustable budget in Aurora.
//!
//! The Legacy Viewer keeps the 256 nearest lights within the draw distance
//! (RenderLocalLightCount) and draws those in the camera's frustum. The main
//! view here takes up to 4096 (`aurora_render::light_list`), the other views
//! the first 64: the lights whose sphere reaches the frustum come first,
//! nearest first, then the others while room is left. Nearest by distance alone, the worn
//! lights of a crowd around and behind the camera filled the list and the
//! lights in front of it went out as it turned (#1032).
//!
//! A reflection probe's capture has a list of its own (`Scene::probe_lights`):
//! the lights nearest to the probe. The Second Life viewer lights it with the
//! camera's list (calcNearbyLights returns at once under gCubeSnapshot), which
//! holds four times as many lights and does not follow the view; with ours,
//! each capture kept the lights the camera happened to face, and the light of
//! a room with more lamps than the list jumped as one walked around in it.
//!
//! The user's studio lights (`snapshot::placed_lights`, Aurora's own) come
//! before them all and outside the user's maximum: the user put them there.
//! Those with a beam take the first shadow maps. With "Only studio lights"
//! on, they are the only ones (`LightView::world_lights`).

use super::{CullView, Scene};
use crate::snapshot::gobos;
use crate::snapshot::painting::lamps;
use crate::snapshot::placed_lights::{FrameLight, is_placed, sharpen};
use crate::world::World;
use aurora_render::projector_shadows::MAX_PROJECTOR_SHADOWS;
use aurora_render::{PointLight, ProbeCapture, ProbeFrame, Projector, Renderer, SpotShadow};
use glam::Vec3;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::time::Instant;
use uuid::Uuid;

/// Size of the frame's light list.
pub(crate) const LIST: usize = aurora_render::light_list::MAX;
/// The lights of the frame's uniform, all there were before the list: with
/// no more than these, allowed or there, nothing of the list runs.
pub(crate) const MAX_LIGHTS: usize = 64;
/// Pixels asked of a projected texture: LL keeps it at full size while its
/// light is drawn; the beam of a light spreads it over whole walls.
const PROJECTED_PIXELS: f32 = 512.0;
/// The same for a studio spot's: the photo is looked at closely, and there
/// are few of them (`placed_lights::MAX`).
const PLACED_PIXELS: f32 = 1024.0;
/// The same for one a probe's capture alone shows: a face of its cube is that
/// wide (`aurora_render::probes::CAPTURE_RES`).
const PROBED_PIXELS: f32 = aurora_render::probes::CAPTURE_RES as f32;
/// Retain a shadow map until a challenger covers 20% more screen area.
const SHADOW_AREA_RETENTION: f32 = 1.2;
/// A fast camera still leaves at least a quarter-second for each fade.
const MAX_SHADOW_FADE_SPEED: f32 = 4.0;
/// What a studio light with a beam (a spot or a softbox) weighs for the
/// shadow maps: more than any projector of the world (`spot_priority` is an
/// angle, under a quarter turn).
const PLACED_PRIORITY: f32 = 100.0;

/// The camera of a frame, for its lights.
#[derive(Clone, Copy)]
pub struct LightView {
    pub eye: Vec3,
    pub forward: Vec3,
    /// The main view's frustum: the lights that reach it come first. With
    /// the second camera's (`CullView::second`), those that reach its view
    /// count as in view too, at their distance from the nearer of the two
    /// eyes (`seen_dist`).
    pub frustum: CullView,
    /// The draw distance: lights whose sphere starts beyond it are left out
    /// (calcNearbyLights' max_dist, RenderFarClip).
    pub range: f32,
    /// Seconds since the previous frame.
    pub dt: f32,
    /// Projectors cast shadows (the setting, with the sun's shadows on).
    pub projector_shadows: bool,
    pub projector_shadow_limit: u8,
    /// How many of them are kept for the torches of a light painting.
    pub painted_maps: u8,
    /// The studio's spots and softboxes cast shadows (`App::placed_shadows`).
    pub placed_shadows: bool,
    /// The world's lights, prims' and worn, light the scene. False: the
    /// studio lights alone do ("Only studio lights", `App::placed_only`).
    pub world_lights: bool,
    /// Keep lights worn by other residents (Preferences › Graphics).
    pub others_attached_lights: bool,
    /// Lights the frame keeps at most (Preferences › Graphics, "Maximum
    /// nearby lights": RenderLocalLightCount); 0, none.
    pub max_lights: usize,
    /// The frame carries a part of a photo, a face of a 360° snapshot or a
    /// film's image: a studio spot's gobo is there at once.
    pub photo: bool,
    /// The frame is one of a light painting's sum (`snapshot::sum_plan`): its
    /// shadow maps are at full strength at once, for the frames compared to
    /// have the same.
    pub steady: bool,
}

/// A light that may enter the frame's list.
#[derive(Debug, Clone, Copy)]
struct Candidate {
    /// Its sphere reaches the main view's frustum.
    in_view: bool,
    /// From the camera to its sphere (calc_light_dist).
    dist: f32,
    /// Object index.
    idx: usize,
    light: PointLight,
    /// A projector's texture, given a table slot once the light is kept.
    texture: Option<Uuid>,
}

/// LLPipeline's calc_light_dist (pipeline.cpp): from the camera to the
/// light's sphere, 0 inside it.
fn light_dist(center: Vec3, radius: f32, eye: Vec3) -> f32 {
    (center.distance(eye) - radius).max(0.0)
}

/// `light_dist` from the main camera, or from the second camera when its
/// view reaches the light's sphere (`reach`) and it is nearer. Aurora's
/// own: the Legacy Viewer has one camera. From the main camera alone, a
/// facelight worn by our avatar went out of the second camera's close-up
/// once the main camera was past the draw distance (#6890).
fn seen_dist(view: &LightView, center: Vec3, radius: f32, reach: f32) -> f32 {
    let d = light_dist(center, radius, view.eye);
    view.frustum
        .second_sees(center, reach)
        .map_or(d, |s| d.min(light_dist(center, radius, s.eye)))
}

/// Whether a light gives any light: calc_light_dist leaves out an intensity
/// under 0.001, renderDeferredLighting a colour (times intensity) whose
/// squared length is under 0.001 and a reach of 1 mm or less.
pub(super) fn gives_light(color: [f32; 4], radius: f32) -> bool {
    let linear = Vec3::new(color[0], color[1], color[2]) * color[3];
    color[3] >= 0.001 && linear.length_squared() >= 0.001 && radius * 1.5 > 0.001
}

/// Keep the frame's lights: those that reach the view first, then the
/// nearest (equal distances in object order, the order they came in), `max`
/// of them at most. The Legacy Viewer's RenderLocalLightCount stops
/// renderDeferredLighting after that many of mNearbyLights, nearest first
/// (indra/newview/pipeline.cpp, originally LGPL 2.1, Linden Research); the
/// list here keeps the lights in view first (#1032), so a small limit keeps
/// the nearest that are seen rather than one behind the camera.
///
/// `grouped` orders the lights past that many, the uniform's, so that each 32
/// of them (a block of `light_list`) stand together: a fragment out of the reach of a
/// block leaves it with one test, and nearest first alone made blocks of
/// rings around the camera, whose reach is everywhere. The nearest still
/// come first, in steps of a third of an octave as the list's slices of
/// depth; within a step, along a Z-order curve ([`place`]). The lights that
/// reach a fragment stay the same. Where they are more than may light it,
/// those of the nearest step do, not the nearest of all.
fn select(lights: &mut Vec<Candidate>, max: usize, grouped: Option<usize>, order: &mut Order) {
    // (what is sorted is a number for each light: a light is 200 bytes, and
    // moving 4096 of them about took half a millisecond)
    let Order { keys, sorted } = order;
    keys.extend(
        (0..)
            .zip(lights.iter())
            .map(|(i, c)| (u64::from(!c.in_view) << 32 | u64::from(c.dist.abs().to_bits()), i)),
    );
    keys.sort_unstable();
    keys.truncate(max.min(LIST));
    if let Some(listed @ [_, ..]) = grouped.and_then(|first| keys.get_mut(first..)) {
        for (key, i) in listed.iter_mut() {
            *key = place(&lights[*i as usize]);
        }
        listed.sort_unstable();
    }
    sorted.extend(keys.iter().map(|&(_, i)| lights[i as usize]));
    std::mem::swap(lights, sorted);
    keys.clear();
    sorted.clear();
}

/// The buffers of [`select`], empty between frames.
#[derive(Default)]
struct Order {
    /// What a light is sorted by, and its number in the list.
    keys: Vec<(u64, u32)>,
    sorted: Vec<Candidate>,
}

/// The place of a light in the order of a grouped list: whether it reaches
/// the view, its step of distance, its cell of 1/64 m along a Z-order curve.
fn place(c: &Candidate) -> u64 {
    // 19 bits an axis: 8 km, the region's corner in the middle
    let cell = ((c.light.position + 4096.0) * 64.0)
        .clamp(Vec3::ZERO, Vec3::splat(524_287.0))
        .as_u64vec3();
    // the bits of a number two apart, for those of the two others
    let spread = |v: u64| {
        let v = (v | v << 32) & 0x001f_0000_0000_ffff;
        let v = (v | v << 16) & 0x001f_0000_ff00_00ff;
        let v = (v | v << 8) & 0x100f_00f0_0f00_f00f;
        let v = (v | v << 4) & 0x10c3_0c30_c30c_30c3;
        (v | v << 2) & 0x1249_2492_4924_9249
    };
    let along = spread(cell.x) | spread(cell.y) << 1 | spread(cell.z) << 2;
    let step = ((c.dist.max(0.25) / 0.25).log2() * 3.0).min(31.0) as u64;
    u64::from(!c.in_view) << 62 | step << 57 | along
}

/// Whether the lights past the uniform's are grouped (AURORA_LIGHT_GROUPS=0:
/// nearest first throughout, for a comparison).
fn groups() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AURORA_LIGHT_GROUPS").map_or(true, |v| v.trim() != "0"))
}

/// Where a light stands, how it falls off and its hue: all that its light
/// depends on but how bright it is.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Spot {
    /// In millimetres: the place of a linked or worn lamp is worked out from
    /// its parent's, and that of its copy may differ in the last digits.
    at: [i32; 3],
    /// The bits of its reach, its falloff and its prim's size.
    shape: [u32; 3],
    /// Its colour as parts of its strongest channel, in 1/1024. A highlight is
    /// held to 1 in each channel of each lamp: a red and a yellow lamp at full
    /// intensity leave it orange, and held as one lamp of their sum, yellow.
    hue: [i32; 3],
}

impl Spot {
    /// None for a light that stays apart: a projector's beam is its own.
    fn of(light: &PointLight) -> Option<Spot> {
        (light.projector.is_none() && light.position.is_finite()).then(|| Spot {
            at: (light.position * 1000.0).round().as_ivec3().to_array(),
            shape: [light.radius, light.falloff, light.source_radius].map(f32::to_bits),
            hue: (light.color / light.color.max_element().max(1e-6) * 1024.0)
                .round()
                .as_ivec3()
                .to_array(),
        })
    }
}

/// The first of the lamps at a [`Spot`] (`merge`).
struct First {
    /// Its place among the lights kept.
    at: usize,
    /// The strongest channel of the strongest of them.
    strongest: f32,
    several: bool,
}

/// Make one light of those of one hue at one spot, their colours added up:
/// lamps rezzed again and again in one place cost no more than one, and none of
/// their light is lost to the limit of a fragment (`light_list`).
///
/// The shaders multiply by a light's colour, so the sum lights as the lamps
/// did, with one exception: a Blinn-Phong highlight is held to 1 for each
/// lamp, and the sum's to its colour (`legacy_local_spec`), the same for
/// lamps at full intensity and less for dimmer ones. So only a list too long
/// for the frame's uniform is merged, and with 64 lights or fewer nothing
/// changes.
///
/// `lights` is in object order, and so are the sums: the same at every
/// frame, which what follows a light's changes needs (rt_light_changes.rs).
/// The first of the lamps names the light: its prim is the one its traced
/// rays pass. The others shadow it as they shadowed one another.
///
/// Gives the lights that now stand for several, by their `idx`, and the part of
/// their colour that the strongest of the lamps gives: the glare of a highlight
/// takes its red once, not once a lamp (object.wgsl `strongest_of`). With any,
/// the frame uses the long list even with 64 lights or fewer
/// (`aurora_render::light_list::used`), or the highlight of the sum is held to
/// that of one lamp.
fn merge(lights: &mut Vec<Candidate>, spots: &mut HashMap<Spot, First>) -> Vec<(usize, f32)> {
    let mut kept = 0;
    for i in 0..lights.len() {
        let c = lights[i];
        let strength = c.light.color.max_element();
        match Spot::of(&c.light).map(|spot| spots.entry(spot)) {
            Some(Entry::Occupied(mut first)) => {
                let first = first.get_mut();
                first.strongest = first.strongest.max(strength);
                first.several = true;
                let into = &mut lights[first.at];
                into.light.color += c.light.color;
                into.in_view |= c.in_view;
                into.dist = into.dist.min(c.dist);
                continue;
            }
            Some(Entry::Vacant(first)) => {
                first.insert(First {
                    at: kept,
                    strongest: strength,
                    several: false,
                });
            }
            None => {}
        }
        lights[kept] = c;
        kept += 1;
    }
    lights.truncate(kept);
    let merged = spots.drain().map(|(_, first)| first).filter(|first| first.several);
    let mut merged: Vec<(usize, f32)> = merged
        .map(|first| {
            let c = &lights[first.at];
            (c.idx, first.strongest / c.light.color.max_element().max(1e-6))
        })
        .collect();
    merged.sort_unstable_by_key(|&(idx, _)| idx);
    merged
}

/// The `merged` lights that `lights` kept, by their place there.
fn in_the_list(merged: &[(usize, f32)], lights: &[Candidate]) -> Vec<(u32, f32)> {
    if merged.is_empty() {
        return Vec::new();
    }
    let places = (0..).zip(lights);
    let found = places.filter_map(|(at, c)| {
        let one = merged.binary_search_by_key(&c.idx, |&(idx, _)| idx).ok()?;
        Some((at, merged[one].1))
    });
    found.collect()
}

/// Whether the lamps at one spot become one light: only with more lights
/// than the uniform holds, both allowed and there. AURORA_LIGHT_MERGE=0
/// keeps each apart, for a comparison.
fn merges(allowed: usize, there: usize) -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    allowed.min(there) > MAX_LIGHTS && *ON.get_or_init(|| std::env::var("AURORA_LIGHT_MERGE").map_or(true, |v| v.trim() != "0"))
}

/// Whether a candidate's `idx` is a studio light's
/// (`select_with_placed`): they count down from the top, objects up from 0.
fn placed_idx(idx: usize) -> bool {
    idx > usize::MAX / 2
}

/// The same for a painted lamp's, whose ids come after the studio lights'.
fn painted_idx(idx: usize) -> bool {
    placed_idx(idx) && (usize::MAX - idx) as u32 >= lamps::SOURCE_ID
}

/// The studio lights put before the `lights` kept, over the user's maximum
/// (`max`) and within the shaders' list, or the frame's uniform while the
/// maximum is no more than it holds: the last lights of the world make room for
/// them. `grouped`: [`select`]'s order, the studio lights counted. Their `idx`
/// is no object's: it follows them from a frame to the next
/// (`PointLight::source_id`).
fn select_with_placed(lights: &mut Vec<Candidate>, max: usize, placed: &[FrameLight], grouped: bool, order: &mut Order) {
    let placed = &placed[..placed.len().min(MAX_LIGHTS)];
    let list = if max > MAX_LIGHTS { LIST } else { MAX_LIGHTS };
    let first = grouped.then_some(MAX_LIGHTS - placed.len());
    select(lights, max.min(list - placed.len()), first, order);
    let first = placed.iter().map(|p| Candidate {
        in_view: true,
        dist: 0.0,
        idx: usize::MAX - p.light.source_id as usize,
        light: p.light,
        texture: p.texture,
    });
    lights.splice(0..0, first);
}

/// The light list's working buffers, kept between frames for their room.
#[derive(Default)]
pub struct Scratch {
    lights: Vec<Candidate>,
    /// The first light at each spot (`merge`).
    spots: HashMap<Spot, First>,
    order: Order,
    /// Objects whose projector is in the list.
    projecting: Vec<usize>,
    /// `Scene::light_objects`, copied: the loop borrows the scene.
    objects: Vec<usize>,
    shadow_map_count: usize,
}

/// Projectors that cast shadows and how far each has faded in:
/// LLPipeline::generateSunShadow's update of mShadowSpotLight. A projector
/// keeps its shadow map while it is among the `targets`; otherwise its
/// shadows fade out, then the map goes to the target that has none.
#[derive(Debug, Default)]
pub struct SpotShadowSlots {
    /// Object index of the projector of each shadow map.
    pub lights: Vec<Option<usize>>,
    pub fade: Vec<f32>,
    last_eye: Option<Vec3>,
}

impl SpotShadowSlots {
    /// LLPipeline ranks the apparent area of projectors. Keep that ranking,
    /// with a small retention margin for the maps already drawn: nearby
    /// lights crossing in priority must not repeatedly trade visible shadows.
    /// `kept` of them are a light painting's alone.
    fn targets(&self, ranked: &mut [(f32, usize)], limit: usize, kept: usize) -> [Option<usize>; MAX_PROJECTOR_SHADOWS] {
        let area = |(angle, idx): &(f32, usize)| {
            let retention = if self.lights.contains(&Some(*idx)) {
                SHADOW_AREA_RETENTION
            } else {
                1.0
            };
            angle * angle * retention
        };
        ranked.sort_by(|a, b| area(b).total_cmp(&area(a)).then(a.1.cmp(&b.1)));
        // (a painted torch weighs nothing: it comes after all the others)
        let (painted, others): (Vec<usize>, Vec<usize>) = ranked.iter().map(|r| r.1).partition(|idx| painted_idx(*idx));
        let mut held = others.into_iter().take(limit.saturating_sub(kept)).chain(painted).take(limit);
        std::array::from_fn(|_| held.next())
    }

    /// `targets`: the projectors that weigh most on screen within the budget.
    /// The fade lasts a second, less as the camera moves faster.
    pub fn update(&mut self, targets: &[Option<usize>], eye: Vec3, dt: f32) {
        let limit = targets.len().min(MAX_PROJECTOR_SHADOWS);
        self.lights.resize(limit, None);
        self.fade.resize(limit, 0.0);
        let speed = self.last_eye.map_or(0.0, |e| e.distance(eye) / dt.max(1e-4));
        self.last_eye = Some(eye);
        let amount = dt * speed.clamp(1.0, MAX_SHADOW_FADE_SPEED);
        // Fade every old owner first, then fill free slots. Assigning while
        // visiting a slot can duplicate an owner which is still fading out.
        for i in 0..limit {
            if self.lights[i].is_some() && targets.contains(&self.lights[i]) {
                self.fade[i] = (self.fade[i] + amount).min(1.0);
            } else {
                self.fade[i] = (self.fade[i] - amount).max(0.0);
                if self.fade[i] == 0.0 || self.lights[i].is_none() {
                    self.lights[i] = None;
                }
            }
        }
        for target in targets.iter().flatten() {
            if self.lights.contains(&Some(*target)) {
                continue;
            }
            if let Some(slot) = self.lights.iter().position(Option::is_none) {
                self.lights[slot] = Some(*target);
                self.fade[slot] = 0.0;
            }
        }
    }

    fn clear(&mut self) {
        *self = SpotShadowSlots::default();
    }

    /// The `targets` have their maps at full strength from this frame on, and
    /// no other projector has one.
    fn at_once(&mut self, targets: &[Option<usize>]) {
        let limit = targets.len().min(MAX_PROJECTOR_SHADOWS);
        self.lights.resize(limit, None);
        for light in &mut self.lights {
            *light = light.filter(|_| targets.contains(light));
        }
        for target in targets.iter().flatten() {
            if !self.lights.contains(&Some(*target))
                && let Some(slot) = self.lights.iter_mut().find(|l| l.is_none())
            {
                *slot = Some(*target);
            }
        }
        self.fade = self.lights.iter().map(|l| if l.is_some() { 1.0 } else { 0.0 }).collect();
    }

    /// How many of `limit` maps no lamp of the scene holds, nor a studio
    /// light: those a light painting's torches can have.
    fn free(&self, limit: usize) -> usize {
        limit.saturating_sub(self.lights.iter().flatten().filter(|idx| !painted_idx(**idx)).count())
    }

    /// The projectors' shadows are off, with a studio spot or softbox lit:
    /// the world's give their maps back at once, as `clear` does without one.
    /// Kept to fade out, they would shadow for a second more, and could hold
    /// the map the studio light waits for.
    fn clear_world(&mut self) {
        for (light, fade) in self.lights.iter_mut().zip(&mut self.fade) {
            if light.is_some_and(|idx| !placed_idx(idx)) {
                (*light, *fade) = (None, 0.0);
            }
        }
    }
}

/// What the world's projectors hold, set aside while the Avatar Studio is on
/// screen (`Scene::light_stage`).
#[derive(Debug, Default)]
pub struct WorldLights {
    pub(super) textures: HashMap<usize, (Uuid, u32)>,
    shadows: SpotShadowSlots,
}

/// LLVOVolume::updateSpotLightPriority: apparent size of a sphere of the
/// light's radius, one radius down its beam and one radius towards the
/// camera (LLPipeline::calcPixelArea's angle; only the order matters).
fn spot_priority(position: Vec3, direction: Vec3, radius: f32, eye: Vec3, forward: Vec3) -> f32 {
    let center = position + direction * radius - forward * radius;
    let mut dist = center.distance(eye);
    if dist < 16.0 {
        // calcPixelArea ramps the distance down for nearby objects
        dist = (dist / 16.0).powi(2) * 16.0;
    }
    (radius * 3f32.sqrt() / dist.max(1e-4)).atan()
}

/// What a light of the list weighs for a shadow map; None for one that casts
/// none: a light all round, a projector of the world with their shadows off
/// or behind the half-space in front of the camera. One that reaches the
/// second camera's view weighs there too, the larger of the two: its picture
/// shares the maps, and drew the light through the walls without one. A
/// studio spot or softbox weighs wherever it is: a front light stands behind
/// the camera.
fn shadow_weight(light: &PointLight, view: &LightView) -> Option<f32> {
    let projector = light.projector?;
    if lamps::is_painted(light) {
        // (what is left once every other one has its own)
        return view.placed_shadows.then_some(0.0);
    }
    if is_placed(light) {
        return view.placed_shadows.then_some(PLACED_PRIORITY);
    }
    if !view.projector_shadows {
        return None;
    }
    let weight = |eye, forward| spot_priority(light.position, projector.direction, light.radius / 1.5, eye, forward);
    let ahead = view.forward.dot(light.position - view.eye) > -light.radius;
    let main = ahead.then(|| weight(view.eye, view.forward));
    let second = view
        .frustum
        .second_sees(light.position, light.radius)
        .map(|s| weight(s.eye, s.forward));
    main.into_iter().chain(second).reduce(f32::max)
}

/// The avatar that wears the light, if any: a parent up its link is one
/// (the attachment's root, or the prim itself; LLViewerObject::isAttachment).
/// A seat's linkset and animesh are not worn: their avatars are children of
/// the prims, not parents.
pub(super) fn worn(world: &World, o: &crate::world::objects::Object) -> Option<Uuid> {
    let mut current = o;
    for _ in 0..4 {
        let parent = world.objects.parent_of(current).and_then(|i| world.objects.get(i))?;
        if parent.is_avatar() {
            return Some(parent.full_id);
        }
        current = parent;
    }
    None
}

/// Whether a light enters the frame's list. The photo window's switch
/// (`Scene::attached_lights`) drops every worn light, as the Legacy Viewer's
/// RenderAttachedLights does; the Graphics preference (#2474) drops only
/// those of other avatars and keeps ours, beyond the Legacy Viewer's
/// all-or-nothing setting.
fn light_visible(wearer: Option<Uuid>, agent: Uuid, photo_attached: bool, others_attached: bool) -> bool {
    wearer.is_none() || (photo_attached && (others_attached || wearer == Some(agent)))
}

/// The lights of the reflection probes' captures.
#[derive(Debug, Default)]
pub struct ProbeLights {
    /// The list of the probe being captured, chosen at its first face: the
    /// faces of one cube are lit alike.
    list: Vec<PointLight>,
    /// The textures projected in each probe's last capture, by its cube's
    /// slot, one reference each. Let go between two captures, they would load
    /// again at every one, and light the first of them unloaded.
    textures: HashMap<u32, Vec<Uuid>>,
    /// The gobos of `list`, for the faces still to come (`gobo_held`). The
    /// view's own spots hold them longer than that: kept by every probe, a
    /// spot's last gobo would hold its memory long after its next one came.
    gobos: Vec<Uuid>,
}

/// Whether a light still shows the gobo `id`: one of the view (`shown`), one
/// of the `world` that waits for the Avatar Studio to close, or one of the
/// probe's capture on its way.
fn gobo_held(shown: &HashMap<usize, (Uuid, u32)>, world: Option<&WorldLights>, probed: &ProbeLights, id: &Uuid) -> bool {
    let world = world.map(|kept| &kept.textures);
    let mut held = shown.values().chain(world.into_iter().flat_map(HashMap::values));
    held.any(|(held, _)| held == id) || probed.gobos.contains(id)
}

impl ProbeLights {
    /// The probe of `slot` now projects `textures`; what is no longer needed,
    /// its last capture's and those of the cubes given up (`shown`: whether a
    /// slot holds one), goes to `release`.
    fn hold(&mut self, slot: u32, textures: Vec<Uuid>, shown: impl Fn(u32) -> bool, mut release: impl FnMut(Uuid)) {
        self.textures.retain(|k, held| {
            let kept = *k != slot && shown(*k);
            if !kept {
                held.drain(..).for_each(&mut release);
            }
            kept
        });
        if !textures.is_empty() {
            self.textures.insert(slot, textures);
        }
    }

    /// A face of the capture on its way has its lights; the `last` one, and
    /// the gobos of `list` may go: the next frame is the first to free them.
    fn face_given(&mut self, last: bool) {
        if last {
            self.gobos.clear();
        }
    }

    /// Every texture held, one entry for each reference: none is after.
    pub(super) fn take_textures(&mut self) -> impl Iterator<Item = Uuid> + use<> {
        self.gobos.clear();
        std::mem::take(&mut self.textures).into_values().flatten()
    }
}

impl Scene {
    /// The Avatar Studio opened (`studio`) or closed. Its stage has a light
    /// list of its own: the world's projectors keep their textures and their
    /// shadow maps meanwhile, and shine again as they did. Let go, their
    /// shadows took a second to fade in again, their light going through the
    /// walls until then.
    pub fn light_stage(&mut self, studio: bool) {
        match (studio, self.world_lights.take()) {
            (true, None) => {
                self.world_lights = Some(WorldLights {
                    textures: std::mem::take(&mut self.light_textures),
                    shadows: std::mem::take(&mut self.spot_shadows),
                });
            }
            (false, Some(world)) => {
                for (id, _) in std::mem::replace(&mut self.light_textures, world.textures).into_values() {
                    self.textures.release(&id);
                }
                self.spot_shadows = world.shadows;
            }
            (_, kept) => self.world_lights = kept,
        }
    }

    /// The lights that reach the view, nearest first, then the other
    /// nearest ones (`select`), after the studio lights `placed`, those of
    /// them that cast shadows, and those that stand for several (`merge`,
    /// `FrameParams::lights_merged`).
    pub fn local_lights(
        &mut self,
        world: &World,
        renderer: &mut Renderer,
        view: &LightView,
        placed: &[FrameLight],
    ) -> (Vec<PointLight>, [Option<SpotShadow>; MAX_PROJECTOR_SHADOWS], Vec<(u32, f32)>) {
        let eye = view.eye;
        let now = Instant::now();
        let Scratch {
            mut lights,
            mut spots,
            mut order,
            mut projecting,
            mut objects,
            shadow_map_count,
        } = std::mem::take(&mut self.light_scratch);
        // with no local light allowed, none is even looked at (the Legacy
        // Viewer's calcNearbyLights and renderDeferredLighting skip them all
        // at RenderLocalLightCount 0)
        if view.max_lights > 0 {
            objects.extend(self.light_objects.iter().copied());
        }
        self.light_candidates(world, view, now, &mut objects, &mut lights);
        let merged = if merges(view.max_lights, lights.len()) {
            merge(&mut lights, &mut spots)
        } else {
            Vec::new()
        };
        select_with_placed(&mut lights, view.max_lights, placed, groups(), &mut order);
        let merged = in_the_list(&merged, &lights);
        // the gobos that a worker is making
        let mut making = Vec::new();
        for c in &mut lights {
            if let (Some(mut id), Some(p)) = (c.texture, c.light.projector.as_mut()) {
                if placed_idx(c.idx) && !self.textures.gobo_ready(&id, view.photo) {
                    // the spot keeps the picture it has until then, or its
                    // round beam
                    making.push(id);
                    let Some(shown) = self.shown_instead(c.idx) else {
                        sharpen(p);
                        continue;
                    };
                    id = shown;
                }
                // (the gobo it had is let go before the new one has a place on
                // the card: with the card full, that place is the old one's)
                let slot = self.projected_texture(renderer, c.idx, id);
                // (a studio spot keeps its round beam until its texture is
                // there, and when it never comes: no grey square meanwhile)
                if !placed_idx(c.idx) || self.textures.is_settled(&id) && !self.textures.is_unavailable(&id) {
                    p.texture = slot;
                } else {
                    sharpen(p);
                }
                projecting.push(c.idx);
            }
        }
        projecting.sort_unstable();
        // textures of the projectors that left the list
        let textures = &mut self.textures;
        self.light_textures.retain(|idx, (id, _)| {
            let kept = projecting.binary_search(idx).is_ok();
            if !kept {
                textures.release(id);
            }
            kept
        });
        let (shown, world, probed) = (&self.light_textures, self.world_lights.as_ref(), &self.probe_lights);
        textures.free_idle_gobos(renderer, |id| making.contains(id) || gobo_held(shown, world, probed, id));
        // the projectors of the list that weigh most on screen, among
        // those that reach into the half-space in front of the camera
        // (`shadow_weight`)
        let placed_spot = view.placed_shadows && placed.iter().any(|p| p.light.projector.is_some());
        if view.projector_shadows || placed_spot {
            let mut ranked: Vec<(f32, usize)> = lights
                .iter()
                .filter_map(|c| Some((shadow_weight(&c.light, view)?, c.idx)))
                .collect();
            let limit = usize::from(view.projector_shadow_limit).min(MAX_PROJECTOR_SHADOWS);
            // (without the world's lights, their maps go to the studio's at
            // once, not after a fade no one sees)
            if !view.projector_shadows || !view.world_lights {
                self.spot_shadows.clear_world();
            }
            let targets = self.spot_shadows.targets(&mut ranked, limit, usize::from(view.painted_maps));
            if view.steady {
                self.spot_shadows.at_once(&targets[..limit]);
            } else {
                self.spot_shadows.update(&targets[..limit], eye, view.dt);
            }
            if std::env::var_os("AURORA_PROJECTOR_TRACE").is_some() {
                log::info!(
                    "projector trace: eye={eye:?} targets={targets:?} slots={:?} fade={:?} ranked={ranked:?}",
                    self.spot_shadows.lights,
                    self.spot_shadows.fade
                );
            }
        } else {
            self.spot_shadows.clear();
        }
        let slots = &self.spot_shadows;
        let shadows = std::array::from_fn(|k| {
            let idx = slots.lights.get(k).copied().flatten()?;
            let light = lights.iter().position(|c| c.idx == idx && c.light.projector.is_some())?;
            Some(SpotShadow {
                light: light as u32,
                fade: slots.fade[k],
            })
        });
        let active = shadows.iter().flatten().count();
        if active != shadow_map_count {
            log::info!("projector shadow maps active: {active}, limit {}", view.projector_shadow_limit);
        }
        let list = lights.iter().map(|c| c.light).collect();
        lights.clear();
        projecting.clear();
        self.light_scratch = Scratch {
            lights,
            spots,
            order,
            projecting,
            objects,
            shadow_map_count: active,
        };
        (list, shadows, merged)
    }

    /// How many shadow maps of the `limit` a frame has are free for a light
    /// painting's torches, by the last frame drawn.
    pub fn free_shadow_maps(&self, limit: u8) -> usize {
        self.spot_shadows.free(usize::from(limit).min(MAX_PROJECTOR_SHADOWS))
    }

    /// Give the capture of `probes`, if there is one, its lights: those of
    /// its probe, chosen at the first face and held to the last. `view` is the
    /// frame's, for its switches and its draw distance.
    pub fn probe_lights(
        &mut self,
        world: &World,
        renderer: &mut Renderer,
        view: &LightView,
        placed: &[FrameLight],
        probes: &mut ProbeFrame,
    ) {
        if let Some(capture) = probes.capture {
            if capture.first {
                let mut lights = self.probe_candidates(world, view, placed, &capture, Instant::now());
                let (mut held, mut gobos) = (Vec::new(), Vec::new());
                for c in &mut lights {
                    if let (Some(mut id), Some(p)) = (c.texture, c.light.projector.as_mut()) {
                        // (a gobo on its way: what the view shows meanwhile)
                        if placed_idx(c.idx) && !self.textures.gobo_ready(&id, view.photo) {
                            let Some(shown) = self.shown_instead(c.idx) else {
                                sharpen(p);
                                continue;
                            };
                            id = shown;
                        }
                        p.texture = self.textures.acquire(renderer, id, super::textures::TexSource::Asset);
                        let kept = if gobos::find(&id).is_some() { &mut gobos } else { &mut held };
                        kept.push(id);
                        // (as in the view: `local_lights`)
                        if placed_idx(c.idx) && (!self.textures.is_settled(&id) || self.textures.is_unavailable(&id)) {
                            sharpen(p);
                        }
                    }
                }
                let shown = |slot| probes.probes.iter().any(|p| p.slot[0] == slot);
                let textures = &mut self.textures;
                self.probe_lights.hold(capture.slot, held, shown, |id| textures.release(&id));
                self.probe_lights.list = lights.iter().map(|c| c.light).collect();
                self.probe_lights.gobos = gobos;
            }
            probes.lights.clone_from(&self.probe_lights.list);
            self.probe_lights.face_given(capture.finish);
        }
        for id in self.probe_lights.textures.values().flatten() {
            self.textures.note_usage(id, PROBED_PIXELS);
        }
    }

    /// The lights of a probe's capture: the nearest to the probe among those
    /// that reach what it draws, wherever the camera is and looks. The
    /// default probe draws the terrain to the horizon: its reach is the
    /// view's. The frame's uniform holds them, however many the view may have.
    fn probe_candidates(
        &self,
        world: &World,
        view: &LightView,
        placed: &[FrameLight],
        capture: &ProbeCapture,
        now: Instant,
    ) -> Vec<Candidate> {
        let from = LightView {
            eye: capture.origin,
            range: if capture.sky_only { view.range } else { capture.reach },
            // (from the probe alone: the second camera's eye is not its own)
            frustum: CullView {
                second: None,
                ..view.frustum
            },
            ..*view
        };
        let mut objects = if view.max_lights > 0 {
            self.light_objects.iter().copied().collect()
        } else {
            Vec::new()
        };
        let mut lights = Vec::new();
        self.light_candidates(world, &from, now, &mut objects, &mut lights);
        // (a cube looks everywhere)
        for c in &mut lights {
            c.in_view = true;
        }
        select_with_placed(&mut lights, view.max_lights.min(MAX_LIGHTS), placed, false, &mut Order::default());
        lights
    }

    /// The lights of `objects` that may enter the frame's list, appended to
    /// `lights` (`objects` is left empty). An object that is not loaded
    /// (Advanced › Rendering types) gives no light: its drawing was taken
    /// away, and with it the centre the light would be placed at. Nor does
    /// one loaded again until the sync that draws it lists it
    /// (`ObjGpu::is_light`) and places it, which can come frames after the
    /// option is turned back on. None at all without the world's lights
    /// (`LightView::world_lights`).
    fn light_candidates(&self, world: &World, view: &LightView, now: Instant, objects: &mut Vec<usize>, lights: &mut Vec<Candidate>) {
        if !view.world_lights {
            objects.clear();
            return;
        }
        for idx in objects.drain(..) {
            if !world.parcel_object_visible(idx) {
                continue;
            }
            let Some(o) = world.objects.get(idx) else {
                continue;
            };
            let Some(l) = o.extra.light else {
                continue;
            };
            let Some((center, hud, listed)) = self.gpu.get(idx).map(|g| (g.center, g.hud, g.is_light)) else {
                continue;
            };
            if hud || !listed || !gives_light(l.color, l.radius) || self.hidden_types.unloads_object(world, idx) {
                continue;
            }
            // the wearer is looked up only while a switch drops worn lights
            // (with both on, every light is kept: no walk up its links)
            // (the 360° snapshot's "Hide all avatars" also turns the worn
            // lights off, LLFloater360Capture's sRenderAttachedLights)
            let photo_attached = self.attached_lights && !world.photo_isolation.hide_avatars;
            let filtered = !photo_attached || !view.others_attached_lights;
            if filtered && !light_visible(worn(world, o), world.agent_id, photo_attached, view.others_attached_lights) {
                continue;
            }
            // deferred SL lights reach 1.5x their radius with half the
            // falloff (pipeline.cpp: getLightRadius() * 1.5,
            // getLightFalloff(DEFERRED_LIGHT_FALLOFF = 0.5))
            let radius = (l.radius * 1.5).clamp(0.1, 30.0);
            let dist = seen_dist(view, center, l.radius, radius);
            if dist >= view.range {
                continue;
            }
            // (a photo of the scene without some avatars: nor their lights)
            if world.photo_isolation.drops_worn_lights() && !crate::snapshot::isolate::object_visible(world, idx) {
                continue;
            }
            let mut position = center;
            let mut projector = None;
            let mut texture = None;
            if let Some(image) = o.visual_light_image().filter(|i| !i.texture.is_nil())
                && let Some((pos, rot, _)) = Self::object_transform(world, idx, now, 0)
            {
                // the frustum leaves the prim itself, not its drawn bounds;
                // its texture slot is taken once the light is kept
                position = pos;
                texture = Some(image.texture);
                projector = Some(Projector::new(pos, rot, o.visual_scale(), radius, image.params, 0));
            }
            // the packed light color is already linear (LLLightParams::unpack ->
            // setLinearColor; pipeline.cpp sends getLightLinearColor() as is),
            // times 3.25 for the PBR punctual intensity (multiPointLightF)
            let color = Vec3::new(l.color[0], l.color[1], l.color[2]) * l.color[3] * 3.25;
            // (dark, not left out, in a strobe's picture without who wears it:
            // each of its frames has the same lights)
            let color = if self.replay_gone(world, idx) { Vec3::ZERO } else { color };
            lights.push(Candidate {
                in_view: view.frustum.sphere_visible(position, radius),
                dist,
                idx,
                light: PointLight {
                    position,
                    radius,
                    color,
                    falloff: l.falloff * 0.5,
                    projector,
                    source_radius: o.visual_scale().length() * 0.5,
                    source_id: u32::try_from(idx + 1).unwrap_or(0),
                },
                texture,
            });
        }
    }

    /// What the studio light `idx` shows while a worker makes its next gobo:
    /// the picture it had; None: its round beam.
    fn shown_instead(&self, idx: usize) -> Option<Uuid> {
        self.light_textures.get(&idx).map(|(shown, _)| *shown)
    }

    /// Texture table slot of the texture object `idx` projects, held while
    /// the object stays in the light list.
    fn projected_texture(&mut self, renderer: &mut Renderer, idx: usize, id: Uuid) -> u32 {
        let held = self.light_textures.get(&idx).is_some_and(|(held, _)| *held == id);
        // (asked again each frame: a texture met with the table full gets its
        // slot later, a local image may change it)
        let slot = match self.textures.drawn_slot(&id).filter(|_| held) {
            Some(slot) => slot,
            None => self.textures.acquire(renderer, id, super::textures::TexSource::Asset),
        };
        if let Some((old, _)) = self.light_textures.insert(idx, (id, slot))
            && old != id
        {
            self.textures.release(&old);
        }
        let pixels = if placed_idx(idx) { PLACED_PIXELS } else { PROJECTED_PIXELS };
        self.textures.note_usage(&id, pixels);
        slot
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The list nearest first throughout.
    fn select(lights: &mut Vec<Candidate>, max: usize) {
        super::select(lights, max, None, &mut Order::default());
    }

    fn select_with_placed(lights: &mut Vec<Candidate>, max: usize, placed: &[FrameLight]) {
        super::select_with_placed(lights, max, placed, false, &mut Order::default());
    }

    #[test]
    fn other_avatar_lights_can_be_hidden_without_hiding_our_own() {
        let agent = Uuid::from_u128(1);
        let other = Uuid::from_u128(2);
        // preference off: ours kept, others dropped, unworn kept
        assert!(light_visible(Some(agent), agent, true, false));
        assert!(!light_visible(Some(other), agent, true, false));
        assert!(light_visible(None, agent, true, false));
        assert!(light_visible(Some(other), agent, true, true));
        // photo switch off: every worn light dropped, whatever the preference
        for others in [true, false] {
            assert!(!light_visible(Some(agent), agent, false, others));
            assert!(!light_visible(Some(other), agent, false, others));
            assert!(light_visible(None, agent, false, others));
        }
    }

    /// #2474: the wearer is found from a child prim of an attachment, ours
    /// by the agent id; a seat's linkset is not worn by its sitter.
    #[test]
    fn the_wearer_of_a_light_is_the_avatar_above_its_linkset() {
        let mut w = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for ev in crate::demo::events().into_iter().chain(crate::demo::action_events()) {
            w.apply(ev);
        }
        let own = w.objects.index_of_uuid(&w.agent_id).expect("our avatar");
        let own_local = w.objects.get(own).unwrap().key.local_id;
        let (other, other_id) = w
            .objects
            .avatars()
            .find(|(_, o)| o.full_id != w.agent_id)
            .map(|(_, o)| (o.key.local_id, o.full_id))
            .expect("another demo resident");
        let root = w.objects.index_of_uuid(&crate::demo::action_id(971)).unwrap();
        let child = w.objects.index_of_uuid(&crate::demo::action_id(974)).unwrap();
        let wearer = |w: &World, idx| worn(w, w.objects.get(idx).unwrap());
        assert_eq!((wearer(&w, root), wearer(&w, child)), (None, None));
        // we sit on it: the avatar is the child, the prims stay unworn
        let root_local = w.objects.get(root).unwrap().key.local_id;
        w.objects.get_mut(own).unwrap().parent_id = root_local;
        assert_eq!((wearer(&w, root), wearer(&w, child)), (None, None));
        w.objects.get_mut(own).unwrap().parent_id = 0;
        w.objects.get_mut(root).unwrap().parent_id = other;
        assert_eq!((wearer(&w, root), wearer(&w, child)), (Some(other_id), Some(other_id)));
        w.objects.get_mut(root).unwrap().parent_id = own_local;
        assert_eq!(wearer(&w, child), Some(w.agent_id));
    }

    #[test]
    fn a_projector_keeps_its_shadow_map_while_it_is_a_target() {
        let mut slots = SpotShadowSlots::default();
        let eye = Vec3::ZERO;
        // two targets take the two maps, then fade in over a second
        slots.update(&[Some(7), Some(9)], eye, 0.1);
        assert_eq!(slots.lights, [Some(7), Some(9)]);
        assert_eq!(slots.fade, [0.0, 0.0]);
        for _ in 0..5 {
            slots.update(&[Some(9), Some(7)], eye, 0.1);
        }
        // (whatever their order among the targets)
        assert_eq!(slots.lights, [Some(7), Some(9)]);
        assert!((slots.fade[0] - 0.5).abs() < 1e-5 && (slots.fade[1] - 0.5).abs() < 1e-5);
        for _ in 0..10 {
            slots.update(&[Some(7), Some(9)], eye, 0.1);
        }
        assert_eq!(slots.fade, [1.0, 1.0]);
    }

    #[test]
    fn a_new_target_waits_for_the_fade_out_of_the_one_it_replaces() {
        let mut slots = SpotShadowSlots::default();
        let eye = Vec3::ZERO;
        for _ in 0..12 {
            slots.update(&[Some(1), Some(2)], eye, 0.1);
        }
        // 3 outranks 2: 1 keeps its map, 2 fades out before 3 takes its
        slots.update(&[Some(1), Some(3)], eye, 0.25);
        assert_eq!(slots.lights, [Some(1), Some(2)]);
        assert_eq!(slots.fade, [1.0, 0.75]);
        for _ in 0..3 {
            slots.update(&[Some(1), Some(3)], eye, 0.25);
        }
        assert_eq!(slots.lights, [Some(1), Some(3)]);
        assert_eq!(slots.fade, [1.0, 0.0]);
        slots.update(&[Some(1), Some(3)], eye, 0.25);
        assert_eq!(slots.fade, [1.0, 0.25]);
        // a moving camera shortens the fade (2 m in 0.25 s: 8 m/s)
        slots.update(&[Some(1), Some(3)], Vec3::new(2.0, 0.0, 0.0), 0.25);
        assert_eq!(slots.fade, [1.0, 1.0]);
        // a single target: the other map is given up
        for _ in 0..5 {
            slots.update(&[Some(1), None], Vec3::new(2.0, 0.0, 0.0), 0.25);
        }
        assert_eq!(slots.lights, [Some(1), None]);
    }

    #[test]
    fn a_camera_jump_cannot_remove_a_full_projector_shadow_in_one_frame() {
        let mut slots = SpotShadowSlots::default();
        for _ in 0..70 {
            slots.update(&[Some(1), Some(2)], Vec3::ZERO, 0.016);
        }
        assert_eq!(slots.fade, [1.0, 1.0]);
        slots.update(&[Some(1), Some(3)], Vec3::new(8.0, 0.0, 0.0), 0.016);
        assert_eq!(slots.lights, [Some(1), Some(2)]);
        assert!((slots.fade[1] - 0.936).abs() < 1e-5);
        // Normal stationary-camera fades still take one second.
        slots.update(&[Some(1), Some(3)], Vec3::new(8.0, 0.0, 0.0), 0.016);
        assert!((slots.fade[1] - 0.920).abs() < 1e-5);
    }

    #[test]
    fn nearby_projectors_keep_their_shadow_maps_until_a_clear_priority_change() {
        let slots = SpotShadowSlots {
            lights: vec![Some(1), Some(2)],
            fade: vec![1.0, 1.0],
            ..Default::default()
        };
        for incoming in [0.98, 1.01, 1.04, 1.01, 0.98] {
            let mut ranked = [(incoming, 3), (1.0, 1), (0.99, 2)];
            let targets = slots.targets(&mut ranked, 2, 0);
            assert!(targets.contains(&Some(1)) && targets.contains(&Some(2)));
        }
        let mut ranked = [(1.11, 3), (1.0, 1), (0.99, 2)];
        let targets = slots.targets(&mut ranked, 2, 0);
        assert!(targets.contains(&Some(1)) && targets.contains(&Some(3)));
    }

    #[test]
    fn projector_shadow_retention_never_keeps_a_missing_candidate() {
        let slots = SpotShadowSlots {
            lights: vec![Some(1), Some(2)],
            ..Default::default()
        };
        assert_eq!(slots.targets(&mut [(0.3, 3)], 2, 0)[..2], [Some(3), None]);
        assert_eq!(slots.targets(&mut [], 2, 0), [None; MAX_PROJECTOR_SHADOWS]);
    }

    #[test]
    fn ten_projector_shadows_keep_distinct_slots_and_follow_budget_changes() {
        let targets: Vec<_> = (0..10).map(Some).collect();
        let mut slots = SpotShadowSlots::default();
        for _ in 0..12 {
            slots.update(&targets, Vec3::ZERO, 0.1);
        }
        assert_eq!(slots.lights, targets);
        assert!(slots.fade.iter().all(|&fade| fade == 1.0));
        let reversed: Vec<_> = targets.iter().rev().copied().collect();
        slots.update(&reversed, Vec3::ZERO, 0.1);
        assert_eq!(slots.lights, targets, "ranking changes cannot move retained maps");
        slots.update(&targets[..2], Vec3::ZERO, 0.1);
        assert_eq!(slots.lights, targets[..2]);
        slots.update(&targets, Vec3::ZERO, 0.1);
        assert_eq!(slots.lights, targets);
        assert_eq!(slots.fade[..2], [1.0, 1.0]);
        assert!(slots.fade[2..].iter().all(|&fade| fade == 0.0));
    }

    #[test]
    fn the_second_camera_keeps_the_lights_it_sees() {
        // the main camera 300 m off, past the 128 m draw distance; the
        // second camera 1.2 m before the face (camera/second.rs)
        let mut view = camera(Vec3::new(300.0, 0.0, 1.5), Vec3::NEG_X);
        let face = Vec3::new(0.0, 0.0, 1.6);
        let light = face + Vec3::new(-0.3, 0.0, 0.0);
        assert!(seen_dist(&view, light, 2.0, 3.0) >= view.range);
        let second_eye = Vec3::new(-1.2, 0.0, 1.6);
        let fov = 30f32.to_radians();
        let look = glam::camera::rh::view::look_to_mat4(second_eye, Vec3::X, Vec3::Z);
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(fov, 0.75, 0.05);
        view.frustum = view.frustum.with_second(look, proj, second_eye, fov, [360, 480]);
        // #6890: the facelight lights the second camera's close-up
        assert_eq!(seen_dist(&view, light, 2.0, 3.0), 0.0);
        assert!(view.frustum.sphere_visible(light, 3.0));
        // a light behind the second camera keeps the main camera's distance
        let behind = Vec3::new(-20.0, 0.0, 1.6);
        assert_eq!(seen_dist(&view, behind, 1.0, 1.5), light_dist(behind, 1.0, view.eye));
    }

    #[test]
    fn a_projector_the_second_camera_sees_casts_shadows_there() {
        // behind the main camera, before the second one
        let mut view = camera(Vec3::new(300.0, 0.0, 1.5), Vec3::X);
        view.projector_shadows = true;
        let at = Vec3::new(3.0, 0.0, 1.6);
        let mut light = candidate(&view, 0, at, 2.0).light;
        assert_eq!(shadow_weight(&light, &view), None, "a bulb");
        let params = Vec3::new(1.5, 10.0, 0.0);
        light.projector = Some(Projector::new(at, glam::Quat::IDENTITY, Vec3::ONE, light.radius, params, 0));
        assert_eq!(shadow_weight(&light, &view), None, "behind the only camera");
        let (eye, fov) = (Vec3::new(-1.2, 0.0, 1.6), 30f32.to_radians());
        let second = |forward: Vec3| {
            let look = glam::camera::rh::view::look_to_mat4(eye, forward, Vec3::Z);
            let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(fov, 0.75, 0.05);
            LightView {
                frustum: view.frustum.with_second(look, proj, eye, fov, [360, 480]),
                ..view
            }
        };
        let seen = shadow_weight(&light, &second(Vec3::X)).expect("seen by the second camera");
        assert_eq!(shadow_weight(&light, &second(Vec3::NEG_X)), None, "behind both");
        // the larger of the two views
        let ahead = |v: LightView| LightView { forward: Vec3::NEG_X, ..v };
        let far = shadow_weight(&light, &ahead(view)).expect("ahead of the main camera");
        assert!(seen > far);
        assert_eq!(shadow_weight(&light, &ahead(second(Vec3::X))), Some(seen));
        let off = LightView {
            projector_shadows: false,
            ..second(Vec3::X)
        };
        assert_eq!(shadow_weight(&light, &off), None);
    }

    /// A camera at `eye` looking along `forward`, 60° of vertical field, 16:9.
    fn camera(eye: Vec3, forward: Vec3) -> LightView {
        let fov = 60f32.to_radians();
        let view = glam::camera::rh::view::look_to_mat4(eye, forward, Vec3::Z);
        let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(fov, 16.0 / 9.0, 0.1);
        LightView {
            eye,
            forward,
            frustum: CullView::new(proj * view, eye, 900.0, fov),
            range: 128.0,
            dt: 0.016,
            projector_shadows: true,
            projector_shadow_limit: 2,
            painted_maps: 0,
            placed_shadows: true,
            world_lights: true,
            others_attached_lights: true,
            max_lights: MAX_LIGHTS,
            photo: false,
            steady: false,
        }
    }

    /// The studio lights of a photographer at `view`'s camera, `spots` of
    /// them spots, as the app gives them to the frame.
    fn placed(view: &LightView, count: usize, spots: usize) -> Vec<FrameLight> {
        use crate::snapshot::placed_lights::{Kind, PlacedLights, Stage};
        let stage = Stage {
            origin: (0, 0),
            avatar: (view.eye, glam::Quat::IDENTITY),
            podium: None,
            near: view.eye,
            range: view.range,
        };
        let mut lights = PlacedLights::default();
        for _ in 0..count {
            lights.add(&stage, view.eye, view.eye + view.forward * 3.0).expect("room");
        }
        for l in &mut lights.lights[..spots] {
            l.kind = Kind::Spot;
        }
        lights.frame_lights(&stage, 0, false, &|_| None)
    }

    /// The studio lights are in the list whatever the user's maximum, before
    /// the world's, which keep theirs as far as the shaders' list allows.
    #[test]
    fn the_studio_lights_come_first_and_over_the_maximum() {
        let view = camera(Vec3::new(128.0, 128.0, 25.0), Vec3::X);
        let mut mine = placed(&view, 8, 2);
        let texture = Uuid::from_u128(5);
        mine[0].texture = Some(texture);
        for (max, world) in [(0, 0), (8, 8), (62, 56), (MAX_LIGHTS, 56)] {
            let mut lights: Vec<Candidate> = (0..80)
                .map(|i| candidate(&view, i, view.eye + Vec3::X * (1.0 + i as f32), 1.0))
                .collect();
            select_with_placed(&mut lights, max, &mine);
            assert_eq!(lights.len(), 8 + world, "at a maximum of {max}");
            assert!(lights[..8].iter().all(|c| is_placed(&c.light)));
            assert_eq!(lights[0].texture, Some(texture), "a slot is asked for it");
            assert!(lights[1..8].iter().all(|c| c.texture.is_none()));
            assert!(lights[8..].iter().enumerate().all(|(i, c)| c.idx == i), "the nearest kept");
            // (each followed on its own from a frame to the next)
            let ids: std::collections::HashSet<usize> = lights.iter().map(|c| c.idx).collect();
            assert_eq!(ids.len(), lights.len());
        }
        // with none, the list is as it was
        let world = |view: &LightView| vec![candidate(view, 1, view.eye + Vec3::X, 1.0), candidate(view, 0, view.eye, 1.0)];
        let (mut with, mut without) = (world(&view), world(&view));
        select_with_placed(&mut with, 1, &[]);
        select(&mut without, 1);
        assert_eq!(
            with.iter().map(|c| c.idx).collect::<Vec<_>>(),
            without.iter().map(|c| c.idx).collect::<Vec<_>>()
        );
    }

    /// The projectors' shadows turned off while a studio light has its own:
    /// the world's go at once, the studio light's stays as it is.
    #[test]
    fn the_worlds_projectors_give_their_maps_back_at_once() {
        let view = camera(Vec3::ZERO, Vec3::X);
        let spot = usize::MAX - placed(&view, 1, 1)[0].light.source_id as usize;
        assert!(placed_idx(spot) && !placed_idx(0) && !placed_idx(1 << 24));
        let mut slots = SpotShadowSlots {
            lights: vec![Some(3), Some(spot), None, Some(9)],
            fade: vec![1.0, 0.6, 0.0, 0.3],
            ..Default::default()
        };
        slots.clear_world();
        assert_eq!(slots.lights, [None, Some(spot), None, None]);
        assert_eq!(slots.fade, [0.0, 0.6, 0.0, 0.0]);
    }

    /// As many studio lights with a beam as there can be (spots here): each
    /// has a shadow map of its own.
    #[test]
    fn every_studio_spot_has_a_shadow_map() {
        use std::collections::HashSet;
        let view = camera(Vec3::new(128.0, 128.0, 25.0), Vec3::X);
        let mut lights = Vec::new();
        select_with_placed(&mut lights, MAX_LIGHTS, &placed(&view, 8, 8));
        let mut ranked: Vec<(f32, usize)> = lights
            .iter()
            .filter_map(|c| Some((shadow_weight(&c.light, &view)?, c.idx)))
            .collect();
        let mut slots = SpotShadowSlots::default();
        let targets = slots.targets(&mut ranked, 8, 0);
        slots.update(&targets[..8], view.eye, view.dt);
        let held: HashSet<usize> = slots.lights.iter().copied().flatten().collect();
        assert_eq!(held.len(), 8);
        assert_eq!(held, lights.iter().map(|c| c.idx).collect::<HashSet<_>>());
    }

    /// The frames of a light painting are compared: a shadow that fades in over
    /// them would differ from one to the next, and a torch there for one frame
    /// would never have its own.
    #[test]
    fn a_steady_frame_gives_its_shadow_at_once() {
        let mut slots = SpotShadowSlots {
            lights: vec![Some(3), Some(4), None],
            fade: vec![0.4, 1.0, 0.0],
            ..Default::default()
        };
        slots.at_once(&[Some(4), Some(7), None]);
        let held = |slots: &SpotShadowSlots, idx| slots.lights.iter().position(|l| *l == Some(idx)).map(|k| slots.fade[k]);
        assert_eq!(held(&slots, 4), Some(1.0));
        assert_eq!(held(&slots, 7), Some(1.0));
        assert_eq!(held(&slots, 3), None, "the one it replaces goes at once");
        // (a map keeps its projector: the renderer draws it again otherwise)
        assert_eq!(slots.lights[1], Some(4));
        slots.at_once(&[Some(4), Some(8), Some(9)]);
        assert_eq!(slots.lights[1], Some(4));
        assert!(held(&slots, 7).is_none() && slots.fade == [1.0; 3]);
    }

    /// A painted torch has a map while one is free, and never one a lamp of
    /// the scene holds.
    #[test]
    fn a_painted_torch_never_takes_a_lamps_map() {
        use crate::snapshot::painting::lamps::{Lamp, frame_light};
        use crate::snapshot::placed_lights::Space;
        let view = camera(Vec3::new(128.0, 128.0, 25.0), Vec3::X);
        let torch = Lamp {
            at: glam::DVec3::new(130.0, 128.0, 25.0),
            aim: glam::DVec3::new(132.0, 128.0, 25.0),
            color: Vec3::ONE,
            reach: 3.0,
            torch: true,
        };
        let torch = frame_light(&torch, 0, &Space::World { origin: (0, 0) }, 0);
        let mut lamps: Vec<Candidate> = (0..16)
            .map(|i| {
                let mut c = candidate(&view, i, view.eye + Vec3::X * (30.0 + i as f32), 1.0);
                c.light.projector = Some(Projector::new(
                    c.light.position,
                    glam::Quat::IDENTITY,
                    Vec3::ONE,
                    1.5,
                    Vec3::new(1.5, 0.0, 0.0),
                    0,
                ));
                c
            })
            .collect();
        select_with_placed(&mut lamps, MAX_LIGHTS, &[torch]);
        assert_eq!(lamps.len(), 17);
        let painted = usize::MAX - torch.light.source_id as usize;
        let ranked = |lamps: &[Candidate]| -> Vec<(f32, usize)> {
            let weighed = lamps.iter().filter_map(|c| Some((shadow_weight(&c.light, &view)?, c.idx)));
            weighed.collect()
        };
        let slots = SpotShadowSlots::default();
        let full = slots.targets(&mut ranked(&lamps), 16, 0);
        assert!(!full.contains(&Some(painted)), "{full:?}");
        // but one kept for it
        let kept = slots.targets(&mut ranked(&lamps), 16, 8);
        assert!(kept.contains(&Some(painted)), "{kept:?}");
        assert_eq!(kept.iter().flatten().count(), 9, "nor do the scene's lamps take those");
        let some = slots.targets(&mut ranked(&lamps[..14]), 16, 0);
        assert!(some.contains(&Some(painted)), "{some:?}");
        // and what is free is counted without the torches of the last frame
        let mut slots = SpotShadowSlots::default();
        slots.at_once(&some);
        assert_eq!(slots.lights.iter().flatten().count(), 14);
        assert_eq!(slots.free(16), 3);
        assert_eq!(slots.free(10), 0);
        assert_eq!(SpotShadowSlots::default().free(8), 8);
    }

    /// A studio light with a beam (a spot here) takes a shadow map before the
    /// world's projectors, from behind the camera too, and with their shadows
    /// off it is alone.
    #[test]
    fn a_studio_spot_takes_a_shadow_map_first() {
        let view = camera(Vec3::new(128.0, 128.0, 25.0), Vec3::X);
        let mut prim = candidate(&view, 3, view.eye + Vec3::X * 4.0, 10.0);
        prim.light.projector = Some(Projector::new(
            prim.light.position,
            glam::Quat::IDENTITY,
            Vec3::ONE,
            15.0,
            Vec3::new(1.5, 0.0, 0.0),
            0,
        ));
        let mut mine = placed(&view, 2, 1);
        mine[0].light.position = view.eye - Vec3::X * 40.0;
        let ranked = |view: &LightView| {
            let mut lights = vec![prim];
            select_with_placed(&mut lights, MAX_LIGHTS, &mine);
            let mut ranked: Vec<(f32, usize)> = lights
                .iter()
                .filter_map(|c| Some((shadow_weight(&c.light, view)?, c.idx)))
                .collect();
            let slots = SpotShadowSlots {
                // (the prim's projector holds a map already: 20 % more for it)
                lights: vec![Some(3)],
                fade: vec![1.0],
                ..Default::default()
            };
            slots.targets(&mut ranked, 2, 0)[..2].to_vec()
        };
        let spot = Some(usize::MAX - mine[0].light.source_id as usize);
        assert_eq!(ranked(&view), [spot, Some(3)], "the bulb asks for none");
        let off = LightView {
            projector_shadows: false,
            ..view
        };
        assert_eq!(ranked(&off), [spot, None], "the world's projectors stay without shadows");
        let unlit = LightView {
            placed_shadows: false,
            ..off
        };
        assert_eq!(ranked(&unlit), [None, None], "the photo's shadows off");
    }

    fn candidate(view: &LightView, idx: usize, position: Vec3, radius: f32) -> Candidate {
        Candidate {
            in_view: view.frustum.sphere_visible(position, radius * 1.5),
            dist: light_dist(position, radius, view.eye),
            idx,
            light: PointLight {
                position,
                radius: radius * 1.5,
                color: Vec3::ONE,
                falloff: 0.0,
                projector: None,
                source_radius: 0.0,
                source_id: 0,
            },
            texture: None,
        }
    }

    /// #1032: a crowd's worn lights around and behind the camera no longer
    /// push out the lights it looks at, whichever way it turns.
    #[test]
    fn the_lights_in_view_come_before_nearer_ones_out_of_it() {
        for forward in [Vec3::X, Vec3::NEG_Y, Vec3::new(1.0, 0.0, -1.0).normalize()] {
            let view = camera(Vec3::new(128.0, 128.0, 25.0), forward);
            let side = forward.cross(Vec3::Z).normalize_or(Vec3::Y);
            let mut lights = Vec::new();
            // 80 small worn lights within 4 m behind the camera
            for i in 0..80 {
                let p = view.eye - forward * (3.0 + (i % 8) as f32 * 0.1) + side * ((i / 8) as f32 * 0.3 - 1.5);
                lights.push(candidate(&view, i, p, 0.5));
            }
            // 10 lights 5 to 20 m in front of it
            for i in 0..10 {
                let p = view.eye + forward * (5.0 + i as f32 * 1.5) + side * (i as f32 - 5.0) * 0.5;
                lights.push(candidate(&view, 100 + i, p, 3.0));
            }
            select(&mut lights, MAX_LIGHTS);
            assert_eq!(lights.len(), MAX_LIGHTS);
            let kept: Vec<usize> = lights.iter().map(|c| c.idx).collect();
            assert_eq!(kept[..10], (100..110).collect::<Vec<_>>(), "looking along {forward}");
            // the room left goes to the nearest of the others
            assert!(lights[10..].iter().all(|c| !c.in_view && c.idx < 100));
            assert!(lights[10..].windows(2).all(|w| w[0].dist <= w[1].dist));
        }
    }

    /// Lamps of one hue at one spot are one light of all their colours, named by
    /// the first; whatever else differs keeps two lights apart.
    #[test]
    fn lamps_at_one_spot_become_one_light() {
        let view = camera(Vec3::ZERO, Vec3::X);
        let at = Vec3::new(5.0, 1.0, 2.0);
        let lamp = |idx: usize, change: &dyn Fn(&mut PointLight)| {
            let mut c = candidate(&view, idx, at, 3.0);
            c.light.color = Vec3::new(1.0, 2.0, 4.0);
            c.light.source_id = idx as u32 + 1;
            change(&mut c.light);
            c
        };
        let projector = Projector::new(at, glam::Quat::IDENTITY, Vec3::ONE, 4.5, Vec3::X, 0);
        let mut lights = vec![
            lamp(3, &|_| {}),
            lamp(4, &|l| l.radius += 0.5),
            lamp(5, &|l| l.position.x += 0.000_01),
            lamp(6, &|l| l.falloff = 0.5),
            lamp(7, &|l| l.source_radius = 0.1),
            lamp(8, &|l| l.position.x += 0.005),
            lamp(9, &|l| l.projector = Some(projector)),
            lamp(10, &|l| l.projector = Some(projector)),
            lamp(11, &|l| l.position.x = f32::NAN),
            lamp(12, &|l| l.position.x = f32::NAN),
            lamp(13, &|l| l.color = Vec3::X),
            lamp(14, &|l| l.color *= 0.3),
            lamp(15, &|l| l.color = Vec3::new(1.0, 1.0, 0.0)),
            lamp(16, &|l| l.color = Vec3::X * 0.7),
            lamp(17, &|l| l.color = Vec3::ZERO),
        ];
        let mut spots = HashMap::new();
        let merged = merge(&mut lights, &mut spots);
        let kept: Vec<usize> = lights.iter().map(|c| c.idx).collect();
        assert_eq!(kept, [3, 4, 6, 7, 8, 9, 10, 11, 12, 13, 15, 17]);
        assert!(lights[0].light.color.abs_diff_eq(Vec3::new(1.0, 2.0, 4.0) * 2.3, 1e-5));
        assert_eq!((lights[0].light.position, lights[0].light.source_id), (at, 4));
        assert!(lights[1..9].iter().all(|c| c.light.color == Vec3::new(1.0, 2.0, 4.0)));
        // (a red one and a yellow one stay two: their highlights saturate apart)
        assert!(lights[9].light.color.abs_diff_eq(Vec3::X * 1.7, 1e-5));
        assert_eq!(lights[10].light.color, Vec3::new(1.0, 1.0, 0.0));
        assert!(spots.is_empty(), "the next frame starts anew");
        // the strongest of each: one of the three lamps (1, 1 and 0.3), one of two
        assert_eq!(merged.iter().map(|m| m.0).collect::<Vec<_>>(), [3, 13]);
        for ((_, part), of) in merged.iter().zip([2.3, 1.7]) {
            assert!((part * of - 1.0).abs() < 1e-5, "{part}");
        }
        lights.swap(0, 11);
        let places: Vec<u32> = in_the_list(&merged, &lights).iter().map(|m| m.0).collect();
        assert_eq!(places, [9, 11], "by their places in the list");
        assert!(in_the_list(&merged, &lights[1..9]).is_empty(), "some are past its end");
    }

    /// The blocks of a list past the uniform's lights are small: a stack's
    /// a part of it, not a slice through the whole. The nearest step comes
    /// first, the lights out of view last, and none is lost.
    #[test]
    fn the_lights_of_a_block_stand_together() {
        let view = camera(Vec3::ZERO, Vec3::X);
        // 16 x 16 x 8 lamps in a cube of 2 m, a row 60 m on, some behind
        let mut lights: Vec<Candidate> = (0..2048usize)
            .map(|i| {
                let p = Vec3::new((i % 16) as f32, (i / 16 % 16) as f32, (i / 256) as f32 * 2.0) / 8.0;
                candidate(&view, i, p + Vec3::X * 2.0, 6.0)
            })
            .collect();
        lights.extend((0..64).map(|i| candidate(&view, 3000 + i, Vec3::new(60.0, i as f32 * 0.1, 0.0), 1.0)));
        lights.extend((0..64).map(|i| candidate(&view, 4000 + i, Vec3::new(-10.0, i as f32 * 0.1, 0.0), 1.0)));
        let mut near = lights.clone();
        select(&mut near, LIST);
        let spread = |lights: &[Candidate]| {
            let blocks = lights.chunks(32).map(|block| {
                let mean = block.iter().map(|c| c.light.position).sum::<Vec3>() / block.len() as f32;
                block.iter().map(|c| c.light.position.distance(mean)).fold(0.0, f32::max)
            });
            blocks.fold(0.0, f32::max)
        };
        let nearest = spread(&near[64..2048]);
        let mut order = Order::default();
        super::select(&mut lights, LIST, Some(MAX_LIGHTS), &mut order);
        let grouped = spread(&lights[64..2048]);
        assert!(grouped < 0.5 && nearest > 0.9, "{grouped} m, {nearest} m before");
        let first = |lights: &[Candidate]| lights[..64].iter().map(|c| c.idx).collect::<Vec<_>>();
        assert_eq!(first(&lights), first(&near), "the uniform's lights stay the nearest");
        assert!(lights[2048..2112].iter().all(|c| c.idx >= 3000 && c.idx < 4000));
        assert!(lights[2112..].iter().all(|c| c.idx >= 4000));
        let mut kept: Vec<usize> = lights.iter().map(|c| c.idx).collect();
        kept.sort_unstable();
        assert!(kept.into_iter().eq((0..2048).chain(3000..3064).chain(4000..4064)));
        assert!(order.keys.is_empty() && order.sorted.is_empty());
    }

    /// With a long list the studio lights push the world's on by their number,
    /// and the grouped ones still start with the block after the uniform's.
    #[test]
    fn the_studio_lights_of_a_long_list_count_in_its_blocks() {
        let view = camera(Vec3::new(128.0, 128.0, 25.0), Vec3::X);
        let mine = placed(&view, 5, 0);
        // two rows far apart, a lamp of each in turn as they get further
        let row = |i: usize| view.eye + Vec3::new(20.0 + i as f32 * 0.001, if i.is_multiple_of(2) { 8.0 } else { -8.0 }, 0.0);
        let all: Vec<Candidate> = (0..LIST).map(|i| candidate(&view, i, row(i), 1.0)).collect();
        for (max, world) in [(65, 65), (200, 200), (LIST - 5, LIST - 5), (LIST, LIST - 5)] {
            let mut lights = all.clone();
            super::select_with_placed(&mut lights, max, &mine, true, &mut Order::default());
            assert_eq!(lights.len(), 5 + world, "at a maximum of {max}");
            assert!(lights[..5].iter().all(|c| is_placed(&c.light)));
            assert!(
                lights[5..64].iter().enumerate().all(|(i, c)| c.idx == i),
                "the uniform's: the nearest"
            );
            let mut kept: Vec<usize> = lights[5..].iter().map(|c| c.idx).collect();
            kept.sort_unstable();
            assert!(kept.into_iter().eq(0..world), "each once, the nearest kept");
        }
        // 64 more: a block of each row
        let mut lights = all;
        super::select_with_placed(&mut lights, 59 + 64, &mine, true, &mut Order::default());
        for block in lights[64..].chunks(32) {
            let side = block[0].light.position.y > view.eye.y;
            assert!(
                block.iter().all(|c| (c.light.position.y > view.eye.y) == side),
                "one row in a block"
            );
        }
    }

    /// A lamp's highlight is held to 1 without the long list, and to its own
    /// colour with it (object.wgsl `highlight_most`): the 65th lamp on one spot,
    /// which makes one light of them all, must bring the list with it.
    #[test]
    fn one_lamp_more_on_a_spot_never_dims_its_highlight() {
        let view = camera(Vec3::ZERO, Vec3::X);
        let highlight = |lamps: usize| {
            let mut lights: Vec<Candidate> = (0..lamps).map(|i| candidate(&view, i, Vec3::X * 5.0, 3.0)).collect();
            for c in &mut lights {
                c.light.color = Vec3::splat(3.25);
            }
            let merged = merges(LIST, lights.len()) && !merge(&mut lights, &mut HashMap::new()).is_empty();
            let listed = aurora_render::light_list::used(lights.len(), merged);
            let most = |c: &Candidate| {
                if listed {
                    (c.light.color.max_element() / 3.25).max(1.0)
                } else {
                    1.0
                }
            };
            (listed, lights.iter().map(most).sum::<f32>())
        };
        assert_eq!(highlight(MAX_LIGHTS), (false, 64.0));
        assert_eq!(highlight(MAX_LIGHTS + 1), (true, 65.0));
        // (64 at one spot and one beside them: two lights)
        let mut lights: Vec<Candidate> = (0..65)
            .map(|i| candidate(&view, i, Vec3::X * (5.0 + (i / 64) as f32), 3.0))
            .collect();
        assert!(!merge(&mut lights, &mut HashMap::new()).is_empty() && lights.len() == 2);
        assert!(merge(&mut lights, &mut HashMap::new()).is_empty(), "nothing left to merge");
    }

    /// 64 lights or fewer are drawn as they always were, each apart.
    #[test]
    fn only_a_list_longer_than_the_uniforms_is_merged() {
        assert!(merges(LIST, MAX_LIGHTS + 1));
        assert!(!merges(LIST, MAX_LIGHTS));
        assert!(!merges(MAX_LIGHTS, LIST));
    }

    /// "Maximum nearby lights" (RenderLocalLightCount): the list stops at
    /// the limit, the lights in view and nearest kept, none at 0, and never
    /// more than the shaders hold.
    #[test]
    fn the_light_limit_keeps_the_nearest_lights_in_view() {
        // the most the list holds, past the 64 of the frame's uniform
        const MAX_LIGHTS: usize = LIST;
        let view = camera(Vec3::new(128.0, 128.0, 25.0), Vec3::X);
        let all = || {
            let mut lights: Vec<Candidate> = (0..10)
                .map(|i| candidate(&view, i, view.eye + Vec3::X * (20.0 - i as f32), 1.0))
                .collect();
            // a nearer light behind the camera, out of the view
            lights.push(candidate(&view, 50, view.eye - Vec3::X * 4.0, 0.5));
            // and more than the shaders hold beyond them
            lights.extend((0..MAX_LIGHTS + 16).map(|i| candidate(&view, 100 + i, view.eye + Vec3::X * (40.0 + i as f32), 1.0)));
            lights
        };
        let mut lights = all();
        select(&mut lights, 3);
        let kept: Vec<usize> = lights.iter().map(|c| c.idx).collect();
        assert_eq!(kept, [9, 8, 7], "the three nearest in view, not the one behind");
        let mut lights = all();
        select(&mut lights, 0);
        assert!(lights.is_empty());
        let mut lights = all();
        select(&mut lights, MAX_LIGHTS + 1000);
        assert_eq!(lights.len(), MAX_LIGHTS);
    }

    #[test]
    fn a_light_behind_the_camera_that_reaches_the_view_is_in_view() {
        let view = camera(Vec3::ZERO, Vec3::X);
        // 2 m behind, 3 m of reach: it lights what is just in front
        assert!(candidate(&view, 0, Vec3::new(-2.0, 0.0, 0.0), 2.0).in_view);
        assert!(!candidate(&view, 0, Vec3::new(-5.0, 0.0, 0.0), 2.0).in_view);
        // beside the field, its sphere crossing the side plane
        assert!(candidate(&view, 0, Vec3::new(4.0, 6.0, 0.0), 3.0).in_view);
    }

    #[test]
    fn distance_to_the_sphere_like_calc_light_dist() {
        assert_eq!(light_dist(Vec3::new(10.0, 0.0, 0.0), 4.0, Vec3::ZERO), 6.0);
        assert_eq!(light_dist(Vec3::new(1.0, 0.0, 0.0), 4.0, Vec3::ZERO), 0.0);
    }

    #[test]
    fn lights_that_give_no_light_are_left_out() {
        assert!(gives_light([1.0, 0.8, 0.5, 1.0], 5.0));
        // no intensity, black, or no reach: they took a place in the list
        assert!(!gives_light([1.0, 1.0, 1.0, 0.0], 5.0));
        assert!(!gives_light([0.0, 0.0, 0.0, 1.0], 5.0));
        assert!(!gives_light([0.01, 0.01, 0.01, 1.0], 5.0));
        assert!(!gives_light([1.0, 1.0, 1.0, 1.0], 0.0));
    }

    #[test]
    fn the_projector_that_weighs_most_on_screen_comes_first() {
        let view = camera(Vec3::ZERO, Vec3::X);
        let down = Vec3::NEG_Z;
        let near = spot_priority(Vec3::new(10.0, 0.0, 3.0), down, 10.0, view.eye, view.forward);
        let far = spot_priority(Vec3::new(40.0, 0.0, 3.0), down, 10.0, view.eye, view.forward);
        let small = spot_priority(Vec3::new(10.0, 0.0, 3.0), down, 2.0, view.eye, view.forward);
        assert!(near > far && near > small, "{near} {far} {small}");
    }

    /// Advanced › Rendering types › "Load objects" off: an object that is
    /// not loaded gives no light. Its drawing was taken away, and with it
    /// the centre its light is placed at: the light went to the corner of
    /// the region. Loaded again, it gives its light where it is.
    #[test]
    fn an_object_that_is_not_loaded_gives_no_light() {
        use crate::scene::render_types::Hidden;
        let (mut world, mut scene, prim, _) = crate::scene::picking::tests::scene_with_two_objects();
        world.objects.get_mut_untracked(prim).unwrap().extra.light = Some(aurora_prim::extra::LightParams {
            color: [1.0, 0.8, 0.5, 1.0],
            radius: 5.0,
            cutoff: 0.0,
            falloff: 0.75,
        });
        // (as the sync leaves an object it draws: listed, and placed)
        let draw = |scene: &mut Scene, center| {
            scene.light_objects.insert(prim);
            (scene.gpu[prim].is_light, scene.gpu[prim].center) = (true, center);
        };
        let center = world.objects.get(prim).unwrap().position;
        draw(&mut scene, center);
        // near the corner of the region, where the light of an object not
        // loaded was placed
        let view = camera(Vec3::new(1.0, 1.0, 2.0), Vec3::X);
        let lit = |scene: &Scene| {
            let (mut objects, mut lights) = (scene.light_objects.iter().copied().collect(), Vec::new());
            scene.light_candidates(&world, &view, Instant::now(), &mut objects, &mut lights);
            lights.iter().map(|c| (c.idx, c.light.position)).collect::<Vec<_>>()
        };

        assert_eq!(lit(&scene), [(prim, center)], "loaded");
        scene.hidden_types = Hidden {
            unloaded: true,
            ..Default::default()
        };
        // turned off, before the sync takes its drawing away: still listed
        // and placed, so only the option leaves it out
        let listed = lit(&scene);
        assert!(listed.is_empty(), "not loaded, still listed, yet lit at {listed:?}");
        // (as `stop_drawing` leaves it)
        scene.gpu[prim] = Default::default();
        let off = lit(&scene);
        assert!(off.is_empty(), "not loaded, yet lit at {off:?}");
        // loaded again, before the full sync reaches it (frames later in a
        // busy region): its centre is still zero
        scene.hidden_types = Hidden::default();
        let waiting = lit(&scene);
        assert!(waiting.is_empty(), "not drawn again yet, yet lit at {waiting:?}");
        draw(&mut scene, center);
        assert_eq!(lit(&scene), [(prim, center)], "loaded again");
    }

    /// A lamp worn by an avatar a strobe leaves out for a frame: as many lights
    /// as in the frames of its poses, but nothing on the floor.
    #[test]
    fn a_worn_light_is_dark_without_who_wears_it() {
        let (mut world, mut scene, prim, other) = crate::scene::picking::tests::scene_with_two_objects();
        let light = Some(aurora_prim::extra::LightParams {
            color: [1.0, 0.8, 0.5, 1.0],
            radius: 5.0,
            cutoff: 0.0,
            falloff: 0.75,
        });
        let center = world.objects.get(prim).unwrap().position;
        let id = world.objects.get(prim).unwrap().full_id;
        world.objects.get_mut_untracked(prim).unwrap().pcode = aurora_prim::params::LL_PCODE_LEGACY_AVATAR;
        for idx in [prim, other] {
            world.objects.get_mut_untracked(idx).unwrap().extra.light = light;
            scene.light_objects.insert(idx);
            (scene.gpu[idx].is_light, scene.gpu[idx].center) = (true, center);
        }
        let view = camera(center - Vec3::X * 3.0, Vec3::X);
        let lit = |scene: &Scene, world: &World| {
            let (mut objects, mut lights) = (vec![prim, other], Vec::new());
            scene.light_candidates(world, &view, Instant::now(), &mut objects, &mut lights);
            lights.iter().map(|c| (c.idx, c.light.color != Vec3::ZERO)).collect::<Vec<_>>()
        };
        assert_eq!(lit(&scene, &world), [(prim, true), (other, true)]);
        let gone = crate::scene::replay::Replay {
            subjects: std::sync::Arc::from([id]),
            moment: None,
            stage: None,
        };
        scene.set_replay(&mut world, Some(gone));
        assert_eq!(lit(&scene, &world), [(prim, false), (other, true)]);
        scene.set_replay(&mut world, None);
        assert_eq!(lit(&scene, &world), [(prim, true), (other, true)]);
    }

    /// "Only studio lights": no lamp of the world is in the frame, and it is
    /// back once the switch is off.
    #[test]
    fn the_worlds_lights_can_be_left_out() {
        let (mut world, mut scene, prim, _) = crate::scene::picking::tests::scene_with_two_objects();
        world.objects.get_mut_untracked(prim).unwrap().extra.light = Some(aurora_prim::extra::LightParams {
            color: [1.0, 0.8, 0.5, 1.0],
            radius: 5.0,
            cutoff: 0.0,
            falloff: 0.75,
        });
        let center = world.objects.get(prim).unwrap().position;
        scene.light_objects.insert(prim);
        (scene.gpu[prim].is_light, scene.gpu[prim].center) = (true, center);
        let lit = |world_lights: bool| {
            let view = LightView {
                world_lights,
                ..camera(center - Vec3::X * 3.0, Vec3::X)
            };
            let (mut objects, mut lights) = (vec![prim], Vec::new());
            scene.light_candidates(&world, &view, Instant::now(), &mut objects, &mut lights);
            assert!(objects.is_empty(), "the list is used again at the next frame");
            lights.iter().map(|c| c.idx).collect::<Vec<_>>()
        };
        assert_eq!(lit(true), [prim]);
        assert!(lit(false).is_empty());
        assert_eq!(lit(true), [prim], "back");
    }

    /// The photo's "Avatars" isolation: the lights an avatar left out wears
    /// go with it, those of the scene and of the avatars picked stay.
    #[test]
    fn an_avatar_left_out_of_the_photo_takes_its_lights_along() {
        use crate::snapshot::isolate::Mode;
        let (mut world, mut scene, worn_prim, scene_prim) = crate::scene::picking::tests::scene_with_two_objects();
        let (wearer, wearer_id) = world
            .objects
            .avatars()
            .find(|(_, o)| o.full_id != world.agent_id)
            .map(|(_, o)| (o.key.local_id, o.full_id))
            .expect("another demo resident");
        let center = world.objects.get(scene_prim).unwrap().position;
        for prim in [worn_prim, scene_prim] {
            world.objects.get_mut_untracked(prim).unwrap().extra.light = Some(aurora_prim::extra::LightParams {
                color: [1.0, 0.8, 0.5, 1.0],
                radius: 5.0,
                cutoff: 0.0,
                falloff: 0.75,
            });
            scene.light_objects.insert(prim);
            (scene.gpu[prim].is_light, scene.gpu[prim].center) = (true, center);
        }
        world.objects.get_mut(worn_prim).unwrap().parent_id = wearer;
        let view = camera(center - Vec3::X * 3.0, Vec3::X);
        let lit = |world: &World| {
            let (mut objects, mut lights) = (vec![worn_prim, scene_prim], Vec::new());
            scene.light_candidates(world, &view, Instant::now(), &mut objects, &mut lights);
            lights.iter().map(|c| c.idx).collect::<Vec<_>>()
        };
        assert_eq!(lit(&world), [worn_prim, scene_prim], "no isolation");
        world.photo_isolation.set_open(true);
        world.photo_isolation.set_mode(Mode::Avatars);
        assert_eq!(lit(&world), [scene_prim], "nobody picked");
        world.photo_isolation.toggle(wearer_id);
        assert_eq!(lit(&world), [worn_prim, scene_prim], "its wearer picked");
    }

    /// A probe is lit by the lights nearest to it, whichever way the camera
    /// looks and wherever it stands: the camera's own list follows its view,
    /// and the room's light jumped at each capture.
    #[test]
    fn a_probes_lights_do_not_follow_the_camera() {
        let (mut world, mut scene, near, far) = crate::scene::picking::tests::scene_with_two_objects();
        let places = [(near, Vec3::new(100.0, 100.0, 25.0)), (far, Vec3::new(112.0, 100.0, 25.0))];
        for (idx, at) in places {
            world.objects.get_mut_untracked(idx).unwrap().extra.light = Some(aurora_prim::extra::LightParams {
                color: [1.0, 0.8, 0.5, 1.0],
                radius: 2.0,
                cutoff: 0.0,
                falloff: 0.75,
            });
            scene.light_objects.insert(idx);
            (scene.gpu[idx].is_light, scene.gpu[idx].center) = (true, at);
        }
        let capture = |origin: Vec3, reach: f32| ProbeCapture {
            slot: 1,
            origin,
            near: 0.1,
            reach,
            face: 0,
            sky_only: false,
            finish: false,
            pass: aurora_render::CapturePass::Both,
            first: true,
            light_scale: 1.0,
        };
        let probe = |view: &LightView, reach: f32| {
            let c = capture(Vec3::new(103.0, 100.0, 25.0), reach);
            let lights = scene.probe_candidates(&world, view, &[], &c, Instant::now());
            lights.iter().map(|c| c.idx).collect::<Vec<_>>()
        };
        // between the two, room for one of them
        let from = |forward: Vec3| LightView {
            max_lights: 1,
            ..camera(Vec3::new(106.0, 100.0, 25.0), forward)
        };
        let seen = |view: &LightView| {
            let (mut objects, mut lights) = (vec![near, far], Vec::new());
            scene.light_candidates(&world, view, Instant::now(), &mut objects, &mut lights);
            select(&mut lights, view.max_lights);
            lights.iter().map(|c| c.idx).collect::<Vec<_>>()
        };
        let (west, east) = (from(-Vec3::X), from(Vec3::X));
        assert_eq!((seen(&west), seen(&east)), (vec![near], vec![far]), "the view's");
        assert_eq!((probe(&west, 64.0), probe(&east, 64.0)), (vec![near], vec![near]), "the probe's");
        let away = LightView {
            eye: Vec3::new(240.0, 100.0, 25.0),
            range: 64.0,
            ..east
        };
        assert_eq!(probe(&away, 64.0), [near], "the camera far from both");
        // what reaches nothing the probe draws, and the user's switch
        let all = LightView {
            max_lights: MAX_LIGHTS,
            ..east
        };
        assert_eq!(probe(&all, 64.0), [near, far]);
        assert_eq!(probe(&all, 5.0), [near]);
        assert!(probe(&LightView { max_lights: 0, ..all }, 64.0).is_empty());
    }

    /// The textures a probe projects stay until its next capture does without
    /// them, or its cube is given up.
    #[test]
    fn a_probe_holds_its_projected_textures_between_captures() {
        let [a, b, c] = [1, 2, 3].map(Uuid::from_u128);
        let mut lights = ProbeLights::default();
        let mut hold = |slot, textures: &[Uuid], shown: &[u32]| {
            let mut gone = Vec::new();
            lights.hold(slot, textures.to_vec(), |s| shown.contains(&s), |id| gone.push(id));
            gone.sort();
            gone
        };
        assert!(hold(1, &[a, b], &[]).is_empty());
        assert!(hold(2, &[a], &[1]).is_empty());
        // (its new references are taken before the old ones go)
        assert_eq!(hold(1, &[b, c], &[1, 2]), [a, b]);
        assert_eq!(hold(3, &[], &[1]), [a], "the cube of slot 2 is given up");
        let mut left: Vec<Uuid> = lights.take_textures().collect();
        left.sort();
        assert_eq!(left, [b, c]);
        assert_eq!(lights.take_textures().count(), 0);
    }

    /// A gobo that leaves its spot keeps its memory while something else
    /// draws with it: the faces left of a probe's capture, or the world's
    /// spots that wait for the Avatar Studio to close.
    #[test]
    fn a_gobo_stays_while_a_probe_or_the_worlds_spots_show_it() {
        let (_, mut scene, ..) = crate::scene::picking::tests::scene_with_two_objects();
        let [window, circle] = [gobos::Gobo::Window, gobos::Gobo::SharpCircle].map(gobos::Gobo::asset);
        let held = |scene: &Scene| {
            [window, circle].map(|id| gobo_held(&scene.light_textures, scene.world_lights.as_ref(), &scene.probe_lights, &id))
        };
        let spot = usize::MAX - 1;
        assert_eq!(held(&scene), [false, false]);
        scene.light_textures.insert(spot, (window, 7));
        assert_eq!(held(&scene), [true, false]);
        assert_eq!(scene.shown_instead(spot), Some(window), "until the next one is made");
        assert_eq!(scene.shown_instead(spot - 1), None);
        // the Studio's own spot takes another
        scene.light_stage(true);
        assert_eq!(scene.shown_instead(spot), None, "a spot of another stage");
        scene.light_textures.insert(spot, (circle, 8));
        assert_eq!(held(&scene), [true, true]);
        scene.light_stage(false);
        assert_eq!(held(&scene), [true, false]);
        // the spot takes the circle in the middle of a capture
        scene.probe_lights.gobos = vec![window];
        scene.light_textures.insert(spot, (circle, 8));
        scene.probe_lights.face_given(false);
        assert_eq!(held(&scene), [true, true]);
        scene.probe_lights.face_given(true);
        assert_eq!(held(&scene), [false, true], "no face is left");
        // the logout ends a capture on its way
        scene.probe_lights.gobos = vec![window];
        assert_eq!(scene.probe_lights.take_textures().count(), 0);
        assert_eq!(held(&scene), [false, true]);
    }

    /// The world's projectors come back from the Avatar Studio with the shadow
    /// maps and the textures they had, whatever the stage's did meanwhile.
    #[test]
    fn the_worlds_projectors_wait_out_the_avatar_studio() {
        let (_, mut scene, prim, other) = crate::scene::picking::tests::scene_with_two_objects();
        let held = |scene: &Scene| {
            (
                scene.spot_shadows.lights.clone(),
                scene.spot_shadows.fade.clone(),
                scene.light_textures.clone(),
            )
        };
        scene.spot_shadows.lights = vec![Some(prim), Some(other)];
        scene.spot_shadows.fade = vec![1.0, 0.4];
        scene.light_textures.insert(prim, (Uuid::from_u128(5), 7));
        let world = held(&scene);
        scene.light_stage(false);
        assert_eq!(held(&scene), world, "not in the Studio: nothing to give back");
        scene.light_stage(true);
        assert_eq!(held(&scene), Default::default(), "the stage starts with none");
        scene.spot_shadows.lights = vec![Some(usize::MAX - 1)];
        scene.spot_shadows.fade = vec![0.5];
        scene.light_textures.insert(usize::MAX - 1, (Uuid::from_u128(6), 8));
        let stage = held(&scene);
        scene.light_stage(true);
        assert_eq!(held(&scene), stage, "still open");
        scene.light_stage(false);
        assert_eq!(held(&scene), world);
        assert!(scene.world_lights.is_none());
    }

    /// A linked light that comes before its root has no place yet: listed,
    /// it lit the corner of the region until the root came.
    #[test]
    fn a_linked_light_gives_no_light_before_its_root_comes() {
        let (mut world, mut scene, prim, _) = crate::scene::picking::tests::scene_with_two_objects();
        let region = world.objects.get(prim).unwrap().key.region;
        let add = |world: &mut World, local_id: u32, parent_id: u32, position: Vec3| {
            let mut u = crate::demo::action_avatar(false);
            u.local_id = local_id;
            u.full_id = Uuid::from_u128(local_id.into());
            u.pcode = aurora_prim::params::LL_PCODE_VOLUME;
            u.name_values = String::new();
            u.state = 0;
            u.parent_id = parent_id;
            u.position = position;
            u.rotation = glam::Quat::IDENTITY;
            world.objects.upsert(region, u)
        };
        let lamp = add(&mut world, 9_501, 9_500, Vec3::X);
        world.objects.get_mut_untracked(lamp).unwrap().extra.light = Some(aurora_prim::extra::LightParams {
            color: [1.0, 0.8, 0.5, 1.0],
            radius: 5.0,
            cutoff: 0.0,
            falloff: 0.75,
        });
        scene.gpu.resize_with(world.objects.slots.len(), Default::default);
        // (as `sync_object`: placed only where it has a transform)
        let sync = |scene: &mut Scene, world: &World| {
            if let Some((pos, _, _)) = scene.sync_transform(world, lamp, Instant::now(), None) {
                scene.gpu[lamp].center = pos;
            }
        };
        let view = camera(Vec3::new(1.0, 1.0, 2.0), Vec3::X);
        let lit = |scene: &Scene, world: &World| {
            let (mut objects, mut lights) = (scene.light_objects.iter().copied().collect(), Vec::new());
            scene.light_candidates(world, &view, Instant::now(), &mut objects, &mut lights);
            lights.iter().map(|c| (c.idx, c.light.position)).collect::<Vec<_>>()
        };

        sync(&mut scene, &world);
        let waiting = lit(&scene, &world);
        assert!(waiting.is_empty(), "its root is not known, yet lit at {waiting:?}");
        add(&mut world, 9_500, 0, Vec3::new(3.0, 0.0, 50.0));
        sync(&mut scene, &world);
        assert_eq!(lit(&scene, &world), [(lamp, Vec3::new(4.0, 0.0, 50.0))], "its root came");
    }
}
