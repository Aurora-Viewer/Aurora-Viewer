// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer, Firestorm and Alchemy sources (indra/):
//   [Second Life viewer] newview/llvovolume.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/llvovolume.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Alchemy] newview/llvovolume.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Alchemy's changes to these sources: Copyright (C) Alchemy
// Viewer Project. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Adaptive geometry follows the viewer's texture memory readings so a
//! second driver query or an independent pressure loop is not needed.
//! LLVOVolume::calcLOD (newview/llvovolume.cpp) uses the wearer's extents for rigged attachments
//! in the Second Life viewer, Firestorm and Alchemy. Keep that common
//! distance and the ordinary extent for the entire outfit, even on modest cards.

use super::{Renderer, Scene, World, list_index};
use std::time::{Duration, Instant};

fn pressure(enabled: bool, modest: bool, guarding: bool) -> u8 {
    match (enabled, modest, guarding) {
        (true, _, true) => 2,
        (true, true, _) => 1,
        _ => 0,
    }
}

/// Texture uploads can briefly take the reading back below the limit
/// between two batches: distant outfits have their detail back after a
/// stable recovery, that each failure makes longer, up to `CALM_MOST`.
const CALM: Duration = Duration::from_secs(3);
/// The count below can be wrong: whatever else came or left meanwhile is in
/// it. After so long the detail is tried all the same.
const CALM_MOST: Duration = Duration::from_secs(300);
/// What the outfits give back is counted for so long.
const COUNTED: Duration = Duration::from_secs(10);
/// Most meshes of a place left by teleport go within this time (on a card
/// of 2 GB the last ones took some 25 s). Until then they hold the room of
/// the detail, and their going would be counted for it. Those that go later
/// can make that count wrong, like anything else.
const CLEARED: Duration = Duration::from_secs(30);
/// Detail that stays for so long, or twice the calm, has its room.
const HELD: Duration = Duration::from_secs(60);

/// When distant outfits may have back the detail that a full card took.
///
/// To lose it frees the card within seconds, by about what it takes to
/// load it again. With nothing but a calm to wait for, a crowd went round
/// every few seconds and built 60,000 to 85,000 levels again in the 77 s
/// of a demo. So what the outfits gave back is counted, and their detail
/// returns once the card has room for it. A return that does not hold
/// doubles the calm: that is for the cards whose driver tells nothing, and
/// for whatever the count leaves out.
#[derive(Debug, Default)]
pub(super) struct DetailReturn {
    light: Option<Light>,
    /// When the detail last came back.
    returned: Option<Instant>,
    calm: Duration,
    /// When the meshes of the last place left are gone.
    cleared: Option<Instant>,
}

/// Distant outfits do without their detail.
#[derive(Debug)]
struct Light {
    /// The end of the count; none beside the meshes of a place left.
    counted: Option<Instant>,
    /// The last reading of a card that was short.
    short: Instant,
    /// Bytes of the meshes with the detail, then without it.
    full: u64,
    left: u64,
    told: bool,
}

impl DetailReturn {
    /// The pressure to apply while the card asks for `wanted`: 2 lasts
    /// until the detail may come back. `meshes` are the bytes that they
    /// take, `room` those that they may take more, None when nobody knows.
    /// The textures of a window `behind` went: what they leave is not for
    /// the meshes, since they come back once it is in front.
    fn level(&mut self, wanted: u8, behind: bool, meshes: u64, room: Option<u64>, now: Instant) -> u8 {
        let clearing = self.cleared.is_some_and(|at| now < at);
        let Some(light) = &mut self.light else {
            if wanted >= 2 {
                let held = self
                    .returned
                    .is_none_or(|at| now.saturating_duration_since(at) >= HELD.max(self.calm * 2));
                self.calm = if held { CALM } else { (self.calm * 2).min(CALM_MOST) };
                self.light = Some(Light {
                    counted: (!clearing).then(|| now + COUNTED),
                    short: now,
                    full: meshes,
                    left: meshes,
                    told: false,
                });
            }
            return wanted;
        };
        if light.counted.is_some_and(|end| now < end) {
            light.full = light.full.max(meshes);
            light.left = meshes;
        }
        if wanted >= 2 || behind {
            light.short = now;
            return 2;
        }
        if clearing {
            return 2;
        }
        let calm = now.saturating_duration_since(light.short);
        // (those who left since took their part of it with them)
        let part = meshes.min(light.left) as f64 / light.left.max(1) as f64;
        let detail = (light.full.saturating_sub(light.left) as f64 * part) as u64;
        let fits = room.is_none_or(|room| room >= detail + detail / 4);
        let wait = if fits { self.calm } else { CALM_MOST };
        if calm < wait {
            if calm >= self.calm && !std::mem::replace(&mut light.told, true) {
                log::info!(
                    "geometry policy: distant outfits stay light, their detail took {} MB and there is room for {} MB",
                    detail >> 20,
                    room.unwrap_or(0) >> 20
                );
            }
            return 2;
        }
        // (with nothing counted it was a try, not a return that fails)
        (self.returned, self.light) = (light.counted.map(|_| now), None);
        wanted
    }

    /// A teleport: the calm and the count are those of the place left, whose
    /// objects go from now on. Once they are gone the detail comes back,
    /// whatever the room: nothing tells what it takes here before that.
    pub(super) fn leaves(&mut self, now: Instant) {
        (self.returned, self.calm, self.cleared) = (None, CALM, Some(now + CLEARED));
        if let Some(light) = &mut self.light {
            (light.full, light.counted) = (0, None);
        }
    }
}

/// Keep a border for fast movement and large objects straddling the
/// far clip. Both the sync plan and the camera's event queue use it.
pub(super) fn far_edge(draw_distance: f32, radius: f32) -> f32 {
    draw_distance + 8.0 + 2.0 * radius
}

/// An explicit camera target asks for the high level, even on a tiny
/// rigid accessory. Distance zero also gives it close-up priority.
/// The lighter versions of a rigged high level use the real distance.
pub(super) fn outfit_distance(distance: f32, focused: bool) -> f32 {
    if focused { 0.0 } else { distance }
}

/// When the arena is competing with texture pages, do not spend the
/// highest level on distant clothes still behind a logo or a small card.
/// A full wearer, a close-up and an explicit camera target keep the
/// normal choice. A target's effective distance is zero.
pub(super) fn preview_only(pressure: u8, own: bool, state: u32, distance: f32, fov_y: f32) -> bool {
    pressure >= 2 && !own && state & super::avatar_state::FULL == 0 && super::worn_seen(distance, fov_y) >= 4.0
}

impl Scene {
    /// Camera focus can change while both the eye and the wearer are still.
    /// Revisit the old and new outfits without waiting for the rotating
    /// checks of attachments positioned by the GPU.
    fn focus_outfit(&mut self, focus: Option<usize>) {
        let old = self.impostors.focus;
        if old == focus {
            return;
        }
        self.impostors.focus = focus;
        for (idx, _) in self.list_index.with(list_index::AVATAR_PART) {
            let owner = self.gpu[idx].owner_avatar;
            if owner.is_some() && (owner == old || owner == focus) {
                self.sets.outfit_checks.push(idx);
            }
        }
    }

    pub(crate) fn set_geometry_policy(
        &mut self,
        renderer: &mut Renderer,
        world: &World,
        adaptive: bool,
        modest: bool,
        focus: Option<usize>,
    ) {
        let enabled = adaptive && !self.textures.full_resolution && self.held_at.is_none();
        if !enabled {
            // Opting out always takes effect now.
            self.detail_return = DetailReturn::default();
        }
        let next = pressure(enabled, modest, self.textures.guarding_memory());
        // (a block of meshes on its way to memory of its size is there twice)
        let meshes = renderer.geometry.bytes().saturating_sub(renderer.geometry.passing_bytes());
        let next = self
            .detail_return
            .level(next, self.textures.behind(), meshes, self.textures.mesh_room, Instant::now());
        let wearer = focus.filter(|_| next > 0).and_then(|idx| Self::wearer_avatar(world, idx));
        self.focus_outfit(wearer.map(|(_, idx)| idx));
        if next != self.geometry_pressure || (next > 0 && self.geometry_watch_distance != self.draw_distance) {
            self.sets.lod.invalidate();
        }
        self.geometry_watch_distance = self.draw_distance;
        if self.geometry_pressure != next {
            log::info!(
                "geometry policy: pressure={next} arena_mb={} draw_distance={:.0}",
                renderer.geometry.bytes() >> 20,
                self.draw_distance
            );
            self.geometry_pressure = next;
        }
        renderer.geometry.set_pressure(next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::texture_budget::{guarded_from, room_for_meshes, texture_target};
    use crate::scene::{lod_for, sync_plan::AVATAR_LOD_RADIUS, texture_share::GOAL};
    use aurora_render::vram::VideoMemory;

    #[test]
    fn small_cards_start_early_and_any_adaptive_card_can_react() {
        assert_eq!(pressure(false, true, true), 0);
        assert_eq!(pressure(true, false, false), 0);
        assert_eq!(pressure(true, true, false), 1);
        assert_eq!(pressure(true, false, true), 2);
        assert_eq!(pressure(true, true, true), 2);
    }

    const MB: u64 = 1 << 20;
    /// What the driver leaves the viewer on a card of 2 GB, in MB.
    const BUDGET: u64 = 1633;

    /// What takes the memory of such a card, in MB: the meshes without the
    /// detail of the distant outfits, that detail, the textures once they have
    /// all come, and the rest.
    #[derive(Clone, Copy)]
    struct Place {
        rest: u64,
        textures: u64,
        meshes: u64,
        detail: u64,
    }

    /// Ten minutes there with a rule. The meshes come and leave as fast as on
    /// such a card, read four times a second as `press_share` does; the
    /// textures take a minute or two to come. Tells when the detail came
    /// back, in seconds.
    fn ten_minutes(calm: u8, place: impl Fn(f32) -> Place, mut rule: impl FnMut(u8, u64, Option<u64>, Instant) -> u8) -> Vec<f32> {
        let start = Instant::now();
        let (mut meshes, mut level, mut wanted, mut room) = (0.0, calm, calm, None);
        let mut back = Vec::new();
        for step in 0..12_000 {
            let at = step as f32 / 20.0;
            let Place {
                rest,
                textures,
                meshes: light,
                detail,
            } = place(at);
            let goal = (light + if level < 2 { detail } else { 0 }) as f32;
            meshes = if meshes < goal {
                (meshes + 4.5).min(goal)
            } else {
                (meshes - 6.0).max(goal)
            };
            if step % 5 == 0 {
                let pages = textures.min(at as u64 * 4);
                let video = VideoMemory {
                    budget: BUDGET * MB,
                    usage: (rest + pages + meshes as u64) * MB,
                    allocated: 0,
                    shared_budget: 0,
                    passing: 0,
                };
                // (the cut of the textures is for all those in use)
                let target = texture_target(u64::MAX, pages * MB, Some(video), true);
                let short = (textures * MB) as f64 > target as f64 * GOAL;
                let near = video.usage >= guarded_from(video.budget);
                wanted = if short || near { 2 } else { calm };
                room = room_for_meshes(pages * MB, textures * MB, Some(video), true, None);
            }
            let next = rule(wanted, meshes as u64 * MB, room, start + Duration::from_secs_f32(at));
            if next < 2 && level >= 2 {
                back.push(at);
            }
            level = next;
        }
        back
    }

    /// The first crowd fills the card, the second takes from the textures what
    /// they need. Both fit without the detail.
    const CROWDS: [Place; 2] = [
        Place {
            rest: 415,
            textures: 300,
            meshes: 555,
            detail: 300,
        },
        Place {
            rest: 150,
            textures: 600,
            meshes: 300,
            detail: 300,
        },
    ];

    #[test]
    fn a_crowd_that_does_not_fit_does_not_go_round() {
        for (crowd, calm) in CROWDS.into_iter().zip([1, 0]) {
            // with three stable seconds to wait for and nothing else
            let mut short = None;
            let round = ten_minutes(
                calm,
                |_| crowd,
                |wanted, _, _, now| {
                    if wanted == 2 {
                        short = Some(now);
                    }
                    let waits = short.is_some_and(|at: Instant| now.duration_since(at) < CALM);
                    if waits { 2 } else { wanted }
                },
            );
            assert!(round.len() > 60, "{round:?}");
            let mut rule = DetailReturn::default();
            let back = ten_minutes(
                calm,
                |_| crowd,
                |wanted, meshes, room, now| rule.level(wanted, false, meshes, room, now),
            );
            assert!(back.len() == 1 && back[0] > 300.0, "{back:?}");
        }
    }

    #[test]
    fn the_detail_is_back_in_seconds_once_it_fits() {
        // half of the crowd leaves; or most of it, with less room beside more
        // textures; or something else had the card for the first seconds
        let half = Place {
            rest: 415,
            textures: 200,
            meshes: 400,
            detail: 150,
        };
        let most = Place {
            rest: 415,
            textures: 450,
            meshes: 180,
            detail: 40,
        };
        let clears = |at| Place {
            rest: if at < 20.0 { 915 } else { 415 },
            ..half
        };
        let run = |place: &dyn Fn(f32) -> Place| {
            let mut rule = DetailReturn::default();
            ten_minutes(1, place, |wanted, meshes, room, now| rule.level(wanted, false, meshes, room, now))
        };
        let leave = |left| run(&move |at| if at < 100.0 { CROWDS[0] } else { left });
        for (back, from) in [(leave(half), 100.0), (leave(most), 100.0), (run(&clears), 20.0)] {
            assert!(back.len() == 1 && (from..from + 5.0).contains(&back[0]), "{back:?}");
        }
    }

    #[test]
    fn a_teleport_forgets_the_place_left() {
        use crate::scene::Travel;
        // from the crowd to a place that takes as much, with few people
        let there = Place {
            rest: 415,
            textures: 200,
            meshes: 600,
            detail: 60,
        };
        let start = Instant::now();
        let arrival = start + Duration::from_secs(100);
        let mut rule = DetailReturn::default();
        let mut left = false;
        let back = ten_minutes(
            1,
            |at| if at < 100.0 { CROWDS[0] } else { there },
            |wanted, meshes, room, now| {
                if now >= arrival && !std::mem::replace(&mut left, true) {
                    rule.leaves(now);
                }
                rule.level(wanted, false, meshes, room, now)
            },
        );
        // (half a minute, for the objects of the crowd to go)
        assert!(back.len() == 1 && (130.0..131.0).contains(&back[0]), "{back:?}");
        // even while they are counted
        let mut rule = DetailReturn::default();
        assert_eq!(rule.level(2, false, 900 * MB, None, start), 2);
        let at = |seconds| start + Duration::from_secs(seconds);
        rule.leaves(at(4));
        let mut step = |seconds, meshes| rule.level(1, false, meshes * MB, Some(100 * MB), at(seconds));
        assert_eq!([step(5, 700), step(6, 300), step(33, 300), step(34, 300)], [2, 2, 2, 1]);
        // and when the card is short only then, however little is left of it
        for (short, back) in [(5, 30), (29, 32)] {
            let mut rule = DetailReturn::default();
            rule.leaves(start);
            let mut step = |seconds, wanted, meshes| rule.level(wanted, false, meshes * MB, Some(100 * MB), at(seconds));
            assert_eq!([step(short, 2, 900), step(back - 1, 1, 300), step(back, 1, 300)], [2, 2, 1]);
            // after that, what goes is the detail
            assert_eq!([step(33, 2, 900), step(34, 1, 300)], [2, 2]);
            assert_eq!([step(332, 1, 300), step(333, 1, 300)], [2, 1]);
        }
        // the scene tells it; on foot nothing changes
        let (_, mut scene, _, _) = crate::scene::picking::tests::scene_with_two_objects();
        assert_eq!(scene.detail_return.level(2, false, 900 * MB, None, start), 2);
        let mut full = |step| {
            scene.travels(step);
            scene.detail_return.light.as_ref().map(|light| light.full)
        };
        assert_eq!([full(Travel::Arrived(1)), full(Travel::Granted(1))], [Some(900 * MB), Some(0)]);
    }

    #[test]
    fn a_return_that_does_not_hold_doubles_the_calm() {
        let start = Instant::now();
        let mut rule = DetailReturn::default();
        // (the driver tells nothing)
        let mut step = |at, wanted| rule.level(wanted, false, 0, None, start + Duration::from_secs(at));
        assert_eq!([step(0, 2), step(1, 1), step(2, 2), step(4, 1), step(5, 1)], [2, 2, 2, 2, 1]);
        assert_eq!([step(6, 2), step(11, 1), step(12, 1)], [2, 2, 1]);
        assert_eq!([step(13, 2), step(24, 0), step(25, 0)], [2, 2, 0]);
        // it held for less than a minute; then for one: three seconds again
        assert_eq!([step(84, 2), step(107, 1), step(108, 1)], [2, 2, 1]);
        assert_eq!([step(168, 2), step(170, 1), step(171, 1)], [2, 2, 1]);
        // it is to hold for twice the calm, which is never more than five
        // minutes
        let mut at = 171;
        for (held, wait) in [(59, 6), (59, 12), (59, 24), (59, 48), (95, 96), (191, 192), (383, 300), (599, 300)] {
            at += held;
            assert_eq!(step(at, 2), 2);
            at += wait;
            assert_eq!([step(at - 1, 1), step(at, 1)], [2, 1], "{wait}");
        }
        // somewhere else, three seconds
        let at = |more| start + Duration::from_secs(at + more);
        assert_eq!(rule.level(2, false, 0, None, at(1)), 2);
        rule.leaves(at(1));
        let mut step = |more, wanted| rule.level(wanted, false, 0, None, at(more));
        assert_eq!([step(30, 1), step(31, 1)], [2, 1]);
        assert_eq!([step(40, 2), step(42, 1), step(43, 1)], [2, 2, 1]);
        // (that return was in the place left)
        rule.leaves(at(44));
        let mut step = |more, wanted| rule.level(wanted, false, 0, None, at(more));
        assert_eq!([step(75, 2), step(77, 1), step(78, 1)], [2, 2, 1]);
    }

    #[test]
    fn a_window_behind_keeps_its_room_for_its_textures() {
        let start = Instant::now();
        let mut rule = DetailReturn::default();
        let mut step = |at, wanted, behind| rule.level(wanted, behind, 0, Some(900 * MB), start + Duration::from_secs(at));
        assert_eq!(step(0, 2, false), 2);
        assert!((10..=1000).step_by(10).all(|at| step(at, 1, true) == 2));
        // in front again, they have three seconds to come back first
        assert_eq!([step(1001, 1, false), step(1002, 1, false), step(1003, 1, false)], [2, 2, 1]);
    }

    #[test]
    fn a_wrong_count_does_not_keep_outfits_light_for_ever() {
        let start = Instant::now();
        let mut rule = DetailReturn::default();
        let mut step = |at, wanted, meshes, room| {
            let now = start + Duration::from_secs(at);
            rule.level(wanted, false, meshes * MB, Some(room * MB), now)
        };
        assert_eq!(step(0, 2, 900, 0), 2);
        // 240 MB of a building go with 100 of the outfits, and come back: a
        // quarter more than both is to be free
        assert_eq!([step(1, 1, 700, 400), step(9, 1, 560, 400), step(20, 1, 800, 400)], [2; 3]);
        // (even with no room at all)
        assert_eq!([step(299, 1, 800, 0), step(300, 1, 800, 0)], [2, 1]);
        // then what the outfits take is counted by itself, and what comes
        // later is not theirs
        assert_eq!(
            [
                step(301, 2, 850, 0),
                step(306, 2, 750, 0),
                step(311, 1, 1500, 140),
                step(312, 1, 1500, 140)
            ],
            [2, 2, 2, 1]
        );
        // two returns did not hold: without room, five minutes all the same
        assert_eq!([step(313, 2, 850, 0), step(318, 2, 750, 0)], [2, 2]);
        assert_eq!([step(617, 1, 750, 0), step(618, 1, 750, 0)], [2, 1]);
    }

    #[test]
    fn a_slow_mesh_survives_collection_until_its_last_request_is_withdrawn() {
        use crate::scene::{GEOM_KEEP_FRAMES, GeomKey, GeomState};
        let (_, mut scene, _, _) = crate::scene::picking::tests::scene_with_two_objects();
        let idx = scene.gpu.len();
        scene.gpu.resize_with(idx + 2, Default::default);
        let id = uuid::Uuid::from_u128(41);
        let key = GeomKey::Mesh { id, lod: 2, alt: 0 };
        scene.meshes.want_variant(id, 2, 0);
        scene.geom_insert(key, GeomState::Pending);
        scene.update_mesh_demand(idx, Some(key), None);
        scene.update_mesh_demand(idx + 1, None, Some(key));
        scene.update_mesh_demand(idx, None, None);
        scene.cancel_superseded_meshes();
        for _ in 0..2 {
            scene.frame += GEOM_KEEP_FRAMES + 1;
            scene.collect_unused_geometry(|_| panic!("no ranges were allocated"));
            assert!(scene.geoms.contains_key(&key));
            assert!(scene.meshes.level_pending(&key));
        }
        scene.update_mesh_demand(idx + 1, None, None);
        scene.cancel_superseded_meshes();
        assert!(!scene.geoms.contains_key(&key));
        assert!(!scene.meshes.level_pending(&key));
    }

    #[test]
    fn an_outfit_keeps_its_extent_and_focus_brings_even_a_rigid_accessory_to_high() {
        let fov = 60_f32.to_radians();
        let at = |radius, distance, focused| lod_for(radius, outfit_distance(distance, focused), 1.125, fov);
        assert_eq!(at(AVATAR_LOD_RADIUS, 8.0, false), 3);
        assert!(at(AVATAR_LOD_RADIUS, 24.0, false) < 3);
        assert_eq!(at(AVATAR_LOD_RADIUS, 24.0, true), 3);
        assert!(at(0.05, 8.0, false) < 3);
        assert_eq!(at(0.05, 8.0, true), 3);
    }

    #[test]
    fn only_distant_outfits_behind_a_card_or_logo_use_a_preview_under_pressure() {
        use super::super::avatar_state::{FULL, LOADING};
        let fov = 60_f32.to_radians();
        for state in [0, LOADING] {
            assert!(preview_only(2, false, state, 8.0, fov));
            assert!(!preview_only(1, false, state, 8.0, fov));
            assert!(!preview_only(0, false, state, 8.0, fov));
            assert!(!preview_only(2, true, state, 8.0, fov));
            assert!(!preview_only(2, false, state | FULL, 8.0, fov));
            assert!(!preview_only(2, false, state, 8.0, fov / 3.0));
            assert!(!preview_only(2, false, state, outfit_distance(24.0, true), fov));
        }
    }

    #[test]
    fn changing_focus_rechecks_both_outfits_but_not_the_rest_of_the_crowd() {
        use crate::scene::{sync_plan::FrameState, sync_sets::LodChecks};

        let (mut world, mut scene, a, b) = crate::scene::picking::tests::scene_with_two_objects();
        let start = scene.gpu.len();
        let third = (0..start)
            .find(|&i| i != a && i != b && world.objects.get(i).is_some())
            .expect("demo object");
        for (i, idx) in [a, b, third].into_iter().enumerate() {
            let o = world.objects.get_mut_untracked(idx).expect("outfit");
            o.render.needs_records = false;
            o.shape_dirty = false;
            o.material_dirty = false;
            scene.gpu[idx].owner_avatar = Some(start + i);
            scene.list_index.set(idx, &scene.gpu[idx]);
        }
        let mut frame = |focus| {
            scene.focus_outfit(focus);
            let state = FrameState {
                gpu: &scene.gpu,
                anchors: &scene.anchors,
                geoms: &scene.geoms,
                textures: &scene.textures,
                mat_gen: 0,
                mat_changes: &scene.mat_changes,
                still_huds: true,
            };
            let checks = LodChecks::Events {
                anchored: &[],
                dt: 0.0,
                camera_moved: false,
            };
            let list = scene.sets.frame_list(&world.objects, world.agent_id, 0, start, &state, checks);
            list.items.into_iter().map(|(idx, _)| idx).collect::<Vec<_>>()
        };
        assert_eq!(frame(Some(start)), [a]);
        assert!(frame(Some(start)).is_empty());
        let both = frame(Some(start + 1));
        assert!(both.len() == 2 && both.contains(&a) && both.contains(&b));
        assert_eq!(frame(None), [b]);
    }

    #[test]
    fn edge_leaves_room_for_the_entire_object() {
        assert_eq!(far_edge(64.0, 12.0), 96.0);
    }
}
