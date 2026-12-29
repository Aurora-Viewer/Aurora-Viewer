// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] llcommon/llcriticaldamp.cpp,
//   newview/llhudnametag.cpp, newview/llviewercamera.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// December 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! Avatar name tags that cover each other slide apart (Preferences ›
//! Avatars › Name tags, `Settings::name_tag_declutter`), on both styles.
//! Port of LLHUDNameTag::updateAll (Second Life viewer,
//! indra/newview/llhudnametag.cpp, originally LGPL 2.1; Firestorm carries it
//! unchanged): ten passes over every pair of tags; two that
//! overlap push each other along the line between their centres, mostly up
//! and down for a wide tag, and each tag eases toward its new place
//! (LLSmoothInterpolation::getInterpolant, indra/llcommon/llcriticaldamp.cpp).
//! While the camera moves, the tags keep their places
//! (MAX_STABLE_CAMERA_VELOCITY over LLViewerCamera's velocity stat,
//! indra/newview/llviewercamera.cpp). A tag stays inside the screen, the
//! camera moving or not, as LLHUDNameTag::updateScreenPos keeps it.
//!
//! Aurora's own: a tag slides at most `REACH` of its heights, the screen
//! edges are a setting; a plate pushes with its size at rest, so one that
//! grows under the pointer or changes level pushes nobody meanwhile (it
//! comes to the front instead, `Plates::paint`); and two tags exactly on top
//! of each other part up and down, where the Second Life viewer's push has no
//! direction for them.

use crate::settings::Settings;
use egui::{Rect, Vec2};
use glam::Vec3;
use std::collections::HashMap;
use uuid::Uuid;

/// NUM_OVERLAP_ITERATIONS.
const PASSES: usize = 10;
/// SPRING_STRENGTH.
const SPRING: f32 = 0.7;
/// BUFFER_SIZE: the room kept between two tags, in points.
const BUFFER: f32 = 2.0;
/// MAX_STABLE_CAMERA_VELOCITY, in metres per second.
const STILL_SPEED: f32 = 0.1;

/// A name tag on screen, where its avatar puts it.
pub struct Item {
    pub id: Uuid,
    /// The tag and the chat bubble under it, in egui points; its bottom
    /// middle is where its avatar's point projects.
    pub rect: Rect,
    /// The tag's own height, without its bubble: the unit of `reach`.
    pub height: f32,
}

/// How far a tag may slide, in its own heights (Aurora's limit: the Second
/// Life viewer's push has none).
pub const REACH: f32 = 2.0;
/// POSITION_DAMPING_TC (llhudnametag.cpp): seconds to cover half the way to a
/// new place.
pub const EASE: f32 = 0.2;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Options {
    /// The tag of an avatar in view stays inside the screen.
    pub keep_on_screen: bool,
    /// How far a tag may slide, in its own heights.
    pub reach: f32,
    /// Seconds to cover half the way to its new place.
    pub ease: f32,
}

impl Options {
    pub fn of(s: &Settings) -> Self {
        Self {
            keep_on_screen: s.name_tag_keep_on_screen,
            reach: REACH,
            ease: EASE,
        }
    }
}

/// Where each tag goes (offsets from where its avatar puts it); `screen`
/// is the view. From the avatars' points each time, as the Second Life viewer
/// starts each frame (`updateScreenPos(LLVector2::zero)`).
pub fn solve(items: &[Item], screen: Rect, o: &Options) -> Vec<Vec2> {
    let mut off: Vec<Vec2> = items.iter().map(|it| settle(it, Vec2::ZERO, screen, o)).collect();
    let soft = |it: &Item, off: Vec2| it.rect.translate(off).expand(BUFFER * 0.5);
    for _ in 0..PASSES {
        for i in 0..items.len() {
            for j in i + 1..items.len() {
                let (a, b) = (&items[i], &items[j]);
                let (ra, rb) = (soft(a, off[i]), soft(b, off[j]));
                if !ra.intersects(rb) {
                    continue;
                }
                let overlap = ra.intersect(rb).shrink(BUFFER * 0.5);
                let (w, h) = (overlap.width(), overlap.height());
                let dir = (rb.center() - ra.center()).normalized();
                let dir = if dir == Vec2::ZERO { Vec2::Y } else { dir };
                // half each (the same mass for every tag); the vertical part
                // grows with the tag's width
                let push = |dir: Vec2, r: Rect| {
                    let d = Vec2::new(dir.x, dir.y * r.width() / r.height()).normalized();
                    Vec2::new(d.x * (w * 0.5).min(h * SPRING), d.y * (h * 0.5).min(w * SPRING))
                };
                off[i] = settle(a, off[i] + push(-dir, ra), screen, o);
                off[j] = settle(b, off[j] + push(dir, rb), screen, o);
            }
        }
    }
    off
}

/// `offset` within the tag's reach, then its tag inside the screen
/// (LLHUDNameTag::updateScreenPos).
fn settle(it: &Item, offset: Vec2, screen: Rect, o: &Options) -> Vec2 {
    let limit = o.reach * it.height;
    let length = offset.length();
    let offset = if length > limit { offset * (limit / length) } else { offset };
    inside_screen(it, offset, screen, o)
}

/// `offset` moved so that its tag is inside the screen, when its avatar is
/// in view: the screen comes before the reach.
fn inside_screen(it: &Item, mut offset: Vec2, screen: Rect, o: &Options) -> Vec2 {
    if o.keep_on_screen && screen.contains(it.rect.center_bottom()) {
        let r = it.rect.translate(offset);
        let inside = |lo: f32, hi: f32, min: f32, max: f32| {
            if hi - lo >= max - min {
                min - lo
            } else {
                (min - lo).max(0.0) + (max - hi).min(0.0)
            }
        };
        offset.x += inside(r.left(), r.right(), screen.left(), screen.right());
        offset.y += inside(r.top(), r.bottom(), screen.top(), screen.bottom());
    }
    offset
}

/// LLSmoothInterpolation::calcInterpolant: the part of the way covered in
/// `dt` seconds, `ease` being the time to cover half of it.
pub fn interpolant(dt: f32, ease: f32) -> f32 {
    if ease <= 0.0 {
        1.0
    } else {
        (1.0 - 2f32.powf(-dt / ease)).clamp(0.0, 1.0)
    }
}

/// What the tags keep from one frame to the next.
#[derive(Default)]
pub struct Declutter {
    offsets: HashMap<Uuid, Vec2>,
    /// The camera's position and the time, last frame.
    camera: Option<(Vec3, f64)>,
}

impl Declutter {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// This frame's offset of each of `items`, in their order.
    pub fn update(&mut self, items: &[Item], screen: Rect, o: &Options, eye: Vec3, now: f64) -> Vec<Vec2> {
        let dt = self.camera.map_or(0.0, |(_, t)| (now - t).clamp(0.0, 0.25)) as f32;
        let moving = self.camera.is_some_and(|(e, _)| dt > 0.0 && e.distance(eye) / dt > STILL_SPEED);
        self.camera = Some((eye, now));
        let current: Vec<Vec2> = items
            .iter()
            .map(|it| self.offsets.get(&it.id).copied().unwrap_or(Vec2::ZERO))
            .collect();
        let next = if moving {
            current
        } else {
            let k = interpolant(dt, o.ease);
            solve(items, screen, o)
                .into_iter()
                .zip(&current)
                .map(|(target, &c)| c + (target - c) * k)
                .collect()
        };
        self.offsets = items.iter().map(|it| it.id).zip(next.iter().copied()).collect();
        // the held or eased place is kept as it is, and the tag drawn inside
        // the screen every frame, the camera moving or not
        // (`updateScreenPos(mPositionOffset)` when a tag is drawn)
        items.iter().zip(next).map(|(it, off)| inside_screen(it, off, screen, o)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, pos2, vec2};

    const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, pos2(1000.0, 800.0));
    const OPTIONS: Options = Options {
        keep_on_screen: true,
        reach: REACH,
        ease: EASE,
    };

    fn tag(n: u128, centre: Pos2, size: Vec2) -> Item {
        Item {
            id: Uuid::from_u128(n),
            rect: Rect::from_center_size(centre, size),
            height: size.y,
        }
    }

    fn placed(items: &[Item], off: &[Vec2]) -> Vec<Rect> {
        items.iter().zip(off).map(|(it, o)| it.rect.translate(*o)).collect()
    }

    /// How deep two tags still cover each other: they settle touching, as the
    /// Second Life viewer's push stops where their buffers meet.
    fn cover(a: Rect, b: Rect) -> f32 {
        let i = a.intersect(b);
        i.width().min(i.height()).max(0.0)
    }

    #[test]
    fn two_wide_tags_part_mostly_up_and_down() {
        let items = [
            tag(1, pos2(500.0, 400.0), vec2(120.0, 30.0)),
            tag(2, pos2(510.0, 410.0), vec2(120.0, 30.0)),
        ];
        let off = solve(&items, SCREEN, &OPTIONS);
        let r = placed(&items, &off);
        assert!(cover(r[0], r[1]) < 1.0, "still overlapping: {r:?}");
        // the far one goes up, the near one down, each by a share
        assert!(off[0].y < 0.0 && off[1].y > 0.0, "{off:?}");
        assert!(off[0].y.abs() > off[0].x.abs() && off[1].y.abs() > off[1].x.abs(), "{off:?}");
    }

    #[test]
    fn apart_tags_do_not_move() {
        let items = [
            tag(1, pos2(300.0, 400.0), vec2(120.0, 30.0)),
            tag(2, pos2(600.0, 400.0), vec2(120.0, 30.0)),
        ];
        assert_eq!(solve(&items, SCREEN, &OPTIONS), vec![Vec2::ZERO; 2]);
    }

    #[test]
    fn tags_on_top_of_each_other_still_part() {
        let items = [
            tag(1, pos2(500.0, 400.0), vec2(120.0, 30.0)),
            tag(2, pos2(500.0, 400.0), vec2(120.0, 30.0)),
        ];
        let off = solve(&items, SCREEN, &OPTIONS);
        let r = placed(&items, &off);
        assert!(cover(r[0], r[1]) < 1.0, "{r:?}");
        assert!(off[0].y < 0.0 && off[1].y > 0.0, "{off:?}");
    }

    #[test]
    fn a_tag_slides_no_farther_than_its_reach() {
        // a pile of five: the outer ones would go far without the limit
        let items: Vec<Item> = (0..5).map(|n| tag(n, pos2(500.0, 400.0 + n as f32), vec2(120.0, 30.0))).collect();
        for reach in [0.5, 2.0, 6.0] {
            let o = Options { reach, ..OPTIONS };
            for (it, off) in items.iter().zip(solve(&items, SCREEN, &o)) {
                assert!(off.length() <= reach * it.height + 1e-3, "reach {reach}: {off:?}");
            }
        }
    }

    #[test]
    fn a_tag_in_view_stays_inside_the_screen() {
        // its avatar at the top edge: the tag would stick out above it
        let items = [tag(1, pos2(500.0, 5.0), vec2(120.0, 30.0))];
        let off = solve(&items, SCREEN, &OPTIONS);
        assert_eq!(off[0], vec2(0.0, 10.0));
        let off = solve(
            &items,
            SCREEN,
            &Options {
                keep_on_screen: false,
                ..OPTIONS
            },
        );
        assert_eq!(off[0], Vec2::ZERO);
        // its avatar out of view: no tag pulled in along the edge
        let items = [tag(1, pos2(-80.0, 400.0), vec2(120.0, 30.0))];
        assert_eq!(solve(&items, SCREEN, &OPTIONS)[0], Vec2::ZERO);
    }

    #[test]
    fn the_slide_covers_half_the_way_in_the_ease() {
        assert!((interpolant(0.2, 0.2) - 0.5).abs() < 1e-6);
        assert!((interpolant(0.4, 0.2) - 0.75).abs() < 1e-6);
        assert_eq!(interpolant(0.0, 0.2), 0.0);
        assert_eq!(interpolant(0.1, 0.0), 1.0);
    }

    #[test]
    fn tags_ease_apart_and_hold_while_the_camera_moves() {
        let items = [
            tag(1, pos2(500.0, 400.0), vec2(120.0, 30.0)),
            tag(2, pos2(505.0, 405.0), vec2(120.0, 30.0)),
        ];
        let mut d = Declutter::default();
        let eye = Vec3::ZERO;
        // the first frame has no time step: nothing moves yet
        assert_eq!(d.update(&items, SCREEN, &OPTIONS, eye, 0.0), vec![Vec2::ZERO; 2]);
        let target = solve(&items, SCREEN, &OPTIONS);
        let half = d.update(&items, SCREEN, &OPTIONS, eye, 0.2);
        assert!((half[1] - target[1] * 0.5).length() < 1e-3, "{half:?} {target:?}");
        // a metre in a tenth of a second: the tags keep their places
        let held = d.update(&items, SCREEN, &OPTIONS, Vec3::X, 0.3);
        assert_eq!(held, half);
        // still again: they go on
        let on = d.update(&items, SCREEN, &OPTIONS, Vec3::X, 0.5);
        assert!(on[1].y > half[1].y, "{on:?} {half:?}");
    }

    #[test]
    fn a_tag_stays_inside_the_screen_while_the_camera_moves() {
        let at = |y: f32| [tag(1, pos2(500.0, y), vec2(120.0, 30.0))];
        let mut d = Declutter::default();
        // it appears at the top edge: whole from its first frame
        assert_eq!(d.update(&at(5.0), SCREEN, &OPTIONS, Vec3::ZERO, 0.0), vec![vec2(0.0, 10.0)]);
        // the camera moves: whole at the edge, on its avatar away from it
        for (step, y) in [(1u8, 100.0), (2, 12.0), (3, -5.0), (4, 100.0)] {
            let items = at(y);
            let off = d.update(&items, SCREEN, &OPTIONS, Vec3::X * f32::from(step), f64::from(step) * 0.1);
            assert_eq!(off, vec![vec2(0.0, (15.0 - y).max(0.0))], "step {step}");
        }
        // the setting off: cut by the edge
        let o = Options {
            keep_on_screen: false,
            ..OPTIONS
        };
        assert_eq!(d.update(&at(5.0), SCREEN, &o, Vec3::X * 5.0, 0.5), vec![Vec2::ZERO]);
    }

    #[test]
    fn a_tag_that_leaves_forgets_its_place() {
        let items = [
            tag(1, pos2(500.0, 400.0), vec2(120.0, 30.0)),
            tag(2, pos2(505.0, 405.0), vec2(120.0, 30.0)),
        ];
        let mut d = Declutter::default();
        d.update(&items, SCREEN, &OPTIONS, Vec3::ZERO, 0.0);
        d.update(&items, SCREEN, &OPTIONS, Vec3::ZERO, 0.2);
        d.update(&items[..1], SCREEN, &OPTIONS, Vec3::ZERO, 0.4);
        // back alone where it was: from its avatar's point again
        let back = d.update(&items[1..], SCREEN, &OPTIONS, Vec3::ZERO, 0.6);
        assert_eq!(back, vec![Vec2::ZERO]);
    }
}
