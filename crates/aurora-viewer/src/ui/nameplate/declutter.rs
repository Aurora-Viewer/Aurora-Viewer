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
//! Who gives way is Aurora's own: there both tags of a pair move, half each,
//! so even the tag of the person in front leaves its avatar. Here the
//! nearest tag of a pile stays and the farther ones move around it (the
//! idea of ClifHofmann, pull request #6762; `freedom`). Two people about as
//! far away do not take turns at being the nearest (`far_first`), and the
//! places are worked out again only when something changed (`solved`).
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
/// How much nearer than another, in metres, someone gets before their tag
/// passes in front of the other's.
const HOLD: f32 = 0.25;
/// How far a tag's edges move, in points, before its place is worked out
/// again: less than a screen shows. A plate's size is read back from where
/// it was drawn, so its last digits change as it slides.
const SAME: f32 = 0.05;

/// A name tag on screen, where its avatar puts it.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub id: Uuid,
    /// The tag and the chat bubble under it, in egui points; its bottom
    /// middle is where its avatar's point projects.
    pub rect: Rect,
    /// The tag's own height, without its bubble: the unit of `reach`.
    pub height: f32,
}

impl Item {
    /// Whether a chat bubble makes it taller than its tag.
    fn talks(&self) -> bool {
        self.rect.height() > self.height + SAME
    }

    /// Whether the point its avatar puts it on is in view: only then it is
    /// kept inside the screen.
    fn in_view(&self, screen: Rect) -> bool {
        screen.contains(self.rect.center_bottom())
    }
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
///
/// `items` come far first: the nearest of a pile stays.
pub fn solve(items: &[Item], screen: Rect, o: &Options) -> Vec<Vec2> {
    let mut off: Vec<Vec2> = items.iter().map(|it| settle(it, Vec2::ZERO, screen, o)).collect();
    let soft = |it: &Item, off: Vec2| it.rect.translate(off).expand(BUFFER * 0.5);
    let free = freedom(items);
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
                // each by its freedom, where the reference viewers give every
                // tag the same mass; of two that are to stay (the screen's
                // edge pushed them together), the farther one moves
                let sum = free[i] + free[j];
                let share = if sum > 0.0 { free[i] / sum } else { 1.0 };
                // the vertical part grows with the tag's width
                let push = |dir: Vec2, r: Rect, share: f32| {
                    let d = Vec2::new(dir.x, dir.y * r.width() / r.height()).normalized();
                    Vec2::new(d.x * (w * share).min(h * SPRING), d.y * (h * share).min(w * SPRING))
                };
                let away = push(-dir, ra, share);
                let mut place = within_reach(a, off[i] + away, o);
                let mut wanted = place;
                let mut under = 0.0;
                let talks = a.talks() || b.talks();
                if away.y.abs() >= away.x.abs() && talks {
                    // chat text can be taller than the reach, and is to be
                    // read: the near one makes the room that is missing
                    wanted.y = off[i].y + away.y;
                }
                if away.x.abs() > away.y.abs() && place != off[i] + away {
                    // no room left beside the near one: over or under it
                    let side = if dir.y < 0.0 { 1.0 } else { -1.0 };
                    let step = (h * share * 0.5).min(w * SPRING);
                    let over = Vec2::new(0.0, side * step);
                    place = within_reach(a, place + over, o);
                    wanted = place;
                    if talks {
                        // what the reach takes off these two moves is left
                        // to the near one, up or down: that uncovers a wide
                        // tag sooner than sideways
                        under = side * (off[i] + away + over - place).length().min(step);
                    }
                }
                off[i] = inside_screen(a, place, screen, o);
                // the part the screen's edge does not let it go is left to
                // the near one
                let left = |wanted: f32, now: f32, away: f32| (wanted - now).clamp(away.min(0.0), away.max(0.0));
                let mut rest = Vec2::new(left(wanted.x, off[i].x, away.x), left(wanted.y, off[i].y, away.y));
                if talks {
                    rest.y += under;
                }
                off[j] = settle(b, off[j] + push(dir, rb, 1.0 - share) - rest, screen, o);
            }
        }
    }
    off
}

/// How freely each of `items` (far first) gives way: 0 for a tag no nearer
/// one touches where the avatars put them, 1 for one covered as deep as it is
/// high. In between it grows with the depth, so a tag that starts to touch
/// another begins to move without a jump.
fn freedom(items: &[Item]) -> Vec<f32> {
    let soft: Vec<Rect> = items.iter().map(|it| it.rect.expand(BUFFER * 0.5)).collect();
    let deepest = |i: usize| {
        let covers = soft[i + 1..].iter().map(|near| soft[i].intersect(*near));
        covers.map(|c| c.width().min(c.height())).fold(0.0, f32::max)
    };
    items
        .iter()
        .enumerate()
        .map(|(i, it)| (deepest(i) / it.height).clamp(0.0, 1.0))
        .collect()
}

/// `offset` within the tag's reach, then its tag inside the screen
/// (LLHUDNameTag::updateScreenPos).
fn settle(it: &Item, offset: Vec2, screen: Rect, o: &Options) -> Vec2 {
    inside_screen(it, within_reach(it, offset, o), screen, o)
}

/// `offset`, no longer than the tag's reach.
fn within_reach(it: &Item, offset: Vec2, o: &Options) -> Vec2 {
    let limit = o.reach * it.height;
    let length = offset.length();
    if length > limit { offset * (limit / length) } else { offset }
}

/// `offset` moved so that its tag is inside the screen, when its avatar is
/// in view: the screen comes before the reach.
fn inside_screen(it: &Item, mut offset: Vec2, screen: Rect, o: &Options) -> Vec2 {
    if o.keep_on_screen && it.in_view(screen) {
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
    /// Who was in front of whom last frame, far first (`far_first`).
    order: Vec<Uuid>,
    /// What the places were last worked out from, and those places.
    solved: Option<Solved>,
}

struct Solved {
    items: Vec<Item>,
    screen: Rect,
    options: Options,
    places: Vec<Vec2>,
}

impl Item {
    /// Whether it is where `other` was, to less than a screen shows.
    fn same(&self, other: &Self) -> bool {
        let near = |a: f32, b: f32| (a - b).abs() <= SAME;
        let corners = |a: egui::Pos2, b: egui::Pos2| near(a.x, b.x) && near(a.y, b.y);
        self.id == other.id
            && corners(self.rect.min, other.rect.min)
            && corners(self.rect.max, other.rect.max)
            && near(self.height, other.height)
    }
}

impl Declutter {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Sorts the tags far first. Two people keep last frame's order until the
    /// one behind is nearer by `HOLD`: about as far away, they do not take
    /// turns at being the nearest, standing or walking together.
    pub fn far_first<T>(&mut self, tags: &mut Vec<T>, of: impl Fn(&T) -> (Uuid, f32)) {
        let rank: HashMap<Uuid, usize> = self.order.iter().enumerate().map(|(n, id)| (*id, n)).collect();
        let far = |a: &(Uuid, f32, T), b: &(Uuid, f32, T)| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0));
        let (mut sorted, mut new): (Vec<_>, Vec<_>) = tags
            .drain(..)
            .map(|tag| {
                let (id, d) = of(&tag);
                (id, d, tag)
            })
            .partition(|(id, ..)| rank.contains_key(id));
        sorted.sort_by_key(|(id, ..)| rank[id]);
        // each goes before the first one it is clearly farther than, also past
        // someone between the two who is about as far away as either
        for n in 1..sorted.len() {
            if let Some(at) = sorted[..n].iter().position(|before| sorted[n].1 > before.1 + HOLD) {
                sorted[at..=n].rotate_right(1);
            }
        }
        // someone new has no place to keep
        new.sort_by(far);
        for tag in new {
            let at = sorted.iter().position(|other| far(&tag, other).is_lt()).unwrap_or(sorted.len());
            sorted.insert(at, tag);
        }
        self.order = sorted.iter().map(|(id, ..)| *id).collect();
        tags.extend(sorted.into_iter().map(|(.., tag)| tag));
    }

    /// `solve`, kept until one of its inputs changes: in a still crowd it
    /// would give the same places every frame.
    fn places(&mut self, items: &[Item], screen: Rect, o: &Options) -> &[Vec2] {
        let same = |s: &Solved| {
            s.screen == screen
                && s.options == *o
                && s.items.len() == items.len()
                && s.items
                    .iter()
                    .zip(items)
                    .all(|(a, b)| a.same(b) && a.in_view(screen) == b.in_view(screen))
        };
        let solved = self.solved.take().filter(same).unwrap_or_else(|| Solved {
            items: items.to_vec(),
            screen,
            options: *o,
            places: solve(items, screen, o),
        });
        &self.solved.insert(solved).places
    }

    /// This frame's offset of each of `items` (far first), in their order.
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
            self.places(items, screen, o)
                .iter()
                .zip(&current)
                .map(|(&target, &c)| c + (target - c) * k)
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
        // the far one goes up, the near one stays
        assert!(off[0].y < 0.0 && off[1] == Vec2::ZERO, "{off:?}");
        assert!(off[0].y.abs() > off[0].x.abs(), "{off:?}");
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
        assert!(off[0].y < 0.0 && off[1] == Vec2::ZERO, "{off:?}");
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
        assert!((half[0] - target[0] * 0.5).length() < 1e-3, "{half:?} {target:?}");
        // a metre in a tenth of a second: the tags keep their places
        let held = d.update(&items, SCREEN, &OPTIONS, Vec3::X, 0.3);
        assert_eq!(held, half);
        // still again: they go on
        let on = d.update(&items, SCREEN, &OPTIONS, Vec3::X, 0.5);
        assert!(on[0].y < half[0].y, "{on:?} {half:?}");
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

    const NAME: Vec2 = vec2(120.0, 30.0);

    #[test]
    fn the_nearest_tag_of_each_pile_stays_on_its_avatar() {
        for people in 2..=5 {
            let mut items: Vec<Item> = (0..people).map(|n| tag(n, pos2(300.0, 400.0 + n as f32), NAME)).collect();
            // another pile elsewhere, farther away as a whole
            items.insert(0, tag(11, pos2(700.0, 400.0), NAME));
            items.insert(0, tag(10, pos2(700.0, 405.0), NAME));
            let off = solve(&items, SCREEN, &OPTIONS);
            assert_eq!(off.last(), Some(&Vec2::ZERO), "{people}: {off:?}");
            assert_eq!(off[1], Vec2::ZERO, "{people}: {off:?}");
            let r = placed(&items, &off);
            for i in 0..r.len() {
                for j in i + 1..r.len() {
                    assert!(cover(r[i], r[j]) < 2.0, "{people}: {i} and {j} overlap: {r:?}");
                }
            }
        }
    }

    #[test]
    fn a_tag_without_room_to_give_way_still_uncovers_the_other() {
        // two people side by side, as high: 110 points to go sideways, two
        // heights at most, so the far one goes over the near one
        let beside = [tag(1, pos2(500.0, 400.0), NAME), tag(2, pos2(510.0, 400.0), NAME)];
        let off = solve(&beside, SCREEN, &OPTIONS);
        let r = placed(&beside, &off);
        assert!(cover(r[0], r[1]) < 1.0, "{r:?}");
        assert_eq!(off[1], Vec2::ZERO);
        // at the top edge the far one cannot go up: the near one makes room
        let at_the_top = [tag(1, pos2(500.0, 15.0), NAME), tag(2, pos2(500.0, 18.0), NAME)];
        let off = solve(&at_the_top, SCREEN, &OPTIONS);
        let r = placed(&at_the_top, &off);
        assert!(cover(r[0], r[1]) < 1.0, "{r:?}");
        assert!(r.iter().all(|r| SCREEN.contains_rect(*r)), "{r:?}");
    }

    #[test]
    fn chat_text_taller_than_the_reach_is_uncovered_too() {
        let talking = |n, centre, height| Item {
            height: NAME.y,
            ..tag(n, centre, vec2(NAME.x, height))
        };
        let at = pos2(500.0, 400.0);
        // the far one talks, the near one, both: 60 points of reach are not
        // enough, and the near one goes no farther than what is missing
        for (far, near) in [(150.0, 30.0), (30.0, 150.0), (120.0, 90.0)] {
            let items = [talking(1, at, far), talking(2, at, near)];
            let off = solve(&items, SCREEN, &OPTIONS);
            let r = placed(&items, &off);
            assert!(cover(r[0], r[1]) < 1.0, "{far}, {near}: {r:?}");
            assert!((off[0].length() - REACH * NAME.y).abs() < 1.0, "{far}, {near}: {off:?}");
        }
        // room enough: the near one stays
        let items = [talking(1, at, 60.0), talking(2, at + vec2(0.0, 15.0), 30.0)];
        let off = solve(&items, SCREEN, &OPTIONS);
        let r = placed(&items, &off);
        assert!(cover(r[0], r[1]) < 1.0, "{r:?}");
        assert_eq!(off[1], Vec2::ZERO);
        // nobody talks: the near one of a deep pile stays, whatever is covered
        let pile: Vec<Item> = (0..12).map(|n| tag(n, pos2(500.0, 400.0 + n as f32), NAME)).collect();
        assert_eq!(solve(&pile, SCREEN, &OPTIONS)[11], Vec2::ZERO);
    }

    #[test]
    fn chat_text_beside_a_nearer_tag_is_uncovered_too() {
        // the near one's avatar more to the side than up or down, a point at
        // a time
        for (far, near) in [(120.0, 30.0), (150.0, 30.0), (120.0, 60.0)] {
            for y in -24..=24 {
                let mut last: Option<Vec<Vec2>> = None;
                for x in 10..=40 {
                    let talking = |n, aside, height| Item {
                        height: NAME.y,
                        ..tag(n, pos2(500.0, 400.0) + aside, vec2(NAME.x, height))
                    };
                    let aside = vec2(x as f32, y as f32);
                    let items = [talking(1, Vec2::ZERO, far), talking(2, aside, near)];
                    let off = solve(&items, SCREEN, &OPTIONS);
                    let r = placed(&items, &off);
                    let at = format!("{far}, {near}, {aside:?}: {off:?}");
                    assert!(cover(r[0], r[1]) < 1.0, "{at}");
                    // the far one's own room comes first
                    let used = off[0].length() / (REACH * NAME.y);
                    assert!(off[1] == Vec2::ZERO || used > 0.95, "{at}");
                    let step = |last: Vec<Vec2>| last.iter().zip(&off).all(|(a, b)| (*a - *b).length() < 10.0);
                    assert!(last.is_none_or(step), "a jump: {at}");
                    last = Some(off);
                }
            }
        }
    }

    #[test]
    fn a_tag_begins_to_give_way_without_a_jump() {
        // the nearest one comes down on a pair, half a point at a time: the
        // middle one stays, then moves
        let places = |y: f32| {
            let items = [
                tag(1, pos2(500.0, 415.0), NAME),
                tag(2, pos2(500.0, 400.0), NAME),
                tag(3, pos2(500.0, y), NAME),
            ];
            solve(&items, SCREEN, &OPTIONS)
        };
        let mut last = places(360.0);
        assert_eq!(last[1], Vec2::ZERO);
        for step in 1..=40 {
            let now = places(360.0 + step as f32 * 0.5);
            for (n, (a, b)) in last.iter().zip(&now).enumerate() {
                assert!((*a - *b).length() < 3.0, "step {step}, tag {n}: {a:?} to {b:?}");
            }
            assert_eq!(now[2], Vec2::ZERO);
            last = now;
        }
        assert!(last[1].y > 5.0, "{last:?}");
    }

    #[test]
    fn two_people_about_as_far_away_keep_their_order() {
        let sorted = |d: &mut Declutter, one: f32, two: f32| {
            let mut tags = vec![(Uuid::from_u128(1), one), (Uuid::from_u128(2), two)];
            d.far_first(&mut tags, |t| *t);
            tags.iter().map(|t| t.0.as_u128()).collect::<Vec<_>>()
        };
        let mut d = Declutter::default();
        assert_eq!(sorted(&mut d, 3.0, 3.01), [2, 1]);
        for frame in 0..20 {
            let sway = if frame % 2 == 0 { 0.1 } else { -0.1 };
            assert_eq!(sorted(&mut d, 3.0 + sway, 3.0 - sway), [2, 1], "frame {frame}");
        }
        // the two walk away together, a centimetre apart either way
        for step in 0..40 {
            let (d1, sway) = (3.0 + step as f32 * 0.1, if step % 2 == 0 { 0.01 } else { -0.01 });
            assert_eq!(sorted(&mut d, d1 + sway, d1), [2, 1], "step {step}");
        }
        // one really walks past the other: they change once
        let mut orders: Vec<_> = (0..=20).map(|n| sorted(&mut d, 3.0 + n as f32 * 0.1, 3.0)).collect();
        orders.dedup();
        assert_eq!(orders, [[2, 1], [1, 2]]);
        // exactly as far away: one order, whichever comes first in the list
        let mut d = Declutter::default();
        let first = sorted(&mut d, 5.0, 5.0);
        let mut tags = vec![(Uuid::from_u128(2), 5.0), (Uuid::from_u128(1), 5.0)];
        d.far_first(&mut tags, |t| *t);
        assert_eq!(tags.iter().map(|t| t.0.as_u128()).collect::<Vec<_>>(), first);
        // the setting switched off and on: by the real distances again
        d.clear();
        assert_eq!(sorted(&mut d, 5.0, 4.9), [1, 2]);
    }

    #[test]
    fn someone_between_two_people_does_not_hold_their_order() {
        let sorted = |d: &mut Declutter, metres: [f32; 3]| {
            let mut tags: Vec<_> = (1u128..).map(Uuid::from_u128).zip(metres).collect();
            d.far_first(&mut tags, |t| *t);
            tags.iter().map(|t| t.0.as_u128()).collect::<Vec<_>>()
        };
        let mut d = Declutter::default();
        assert_eq!(sorted(&mut d, [3.5, 3.25, 3.0]), [1, 2, 3]);
        let mut orders = Vec::new();
        for step in 0..=50 {
            let gone = step as f32 * 0.01;
            orders.push(sorted(&mut d, [3.5 - gone, 3.25, 3.0 + gone]));
        }
        // the third is half a metre farther than the first now
        let order = orders.last().unwrap().clone();
        let place = |n| order.iter().position(|id| *id == n);
        assert!(place(3) < place(1), "{order:?}");
        // changed once on the way, and still there: it stays so
        orders.dedup();
        assert_eq!(orders.len(), 2, "{orders:?}");
        assert_eq!(sorted(&mut d, [3.0, 3.25, 3.5]), order);
    }

    #[test]
    fn a_still_crowd_is_worked_out_once() {
        let items = [
            tag(1, pos2(500.0, 400.0), NAME),
            tag(2, pos2(505.0, 405.0), NAME),
            tag(3, pos2(800.0, 400.0), NAME),
        ];
        let mark = vec2(7.0, 7.0);
        // `next` after a still frame of `items`: true when the places were
        // the kept ones, marked in between
        let kept = |next: &[Item], screen: Rect, o: &Options| {
            let mut d = Declutter::default();
            d.places(&items, SCREEN, &OPTIONS);
            d.solved.as_mut().unwrap().places[0] = mark;
            let places = d.places(next, screen, o).to_vec();
            if places[0] != mark {
                assert_eq!(places, solve(next, screen, o));
            }
            places[0] == mark
        };
        assert!(kept(&items, SCREEN, &OPTIONS));
        // a plate's size, read back from where it was drawn: the last digits
        let mut next = items.to_vec();
        next[2].rect.max += vec2(0.0001, -0.0001);
        assert!(kept(&next, SCREEN, &OPTIONS));
        // someone moves, a tag's text grows, a bubble opens under it
        for change in [
            tag(3, pos2(800.5, 400.0), NAME),
            tag(3, pos2(800.0, 400.0), vec2(140.0, 30.0)),
            Item {
                height: 30.0,
                ..tag(3, pos2(800.0, 420.0), vec2(120.0, 70.0))
            },
        ] {
            let mut next = items.to_vec();
            next[2] = change;
            assert!(!kept(&next, SCREEN, &OPTIONS));
        }
        // someone leaves, someone arrives, the nearest changes
        assert!(!kept(&items[..2], SCREEN, &OPTIONS));
        let mut next = items.to_vec();
        next.push(tag(4, pos2(500.0, 400.0), NAME));
        assert!(!kept(&next, SCREEN, &OPTIONS));
        let mut next = items.to_vec();
        next.swap(0, 1);
        assert!(!kept(&next, SCREEN, &OPTIONS));
        // the window or the settings change
        assert!(!kept(&items, SCREEN.shrink(1.0), &OPTIONS));
        let o = Options {
            keep_on_screen: false,
            ..OPTIONS
        };
        assert!(!kept(&items, SCREEN, &o));
    }

    #[test]
    fn a_kept_place_ends_as_the_avatar_leaves_the_view() {
        // the point under the tag goes over the top edge by less than `SAME`
        let at = |bottom: f32| [tag(1, pos2(500.0, bottom - 15.0), NAME)];
        let mut d = Declutter::default();
        for bottom in [0.02, -0.02, 0.02] {
            let expected = solve(&at(bottom), SCREEN, &OPTIONS);
            assert_eq!(expected[0].y > 0.0, bottom > 0.0);
            assert_eq!(d.places(&at(bottom), SCREEN, &OPTIONS), expected, "{bottom}");
        }
    }

    #[test]
    fn a_tag_leaves_its_kept_place_without_a_jump() {
        let still = [tag(1, pos2(500.0, 400.0), NAME), tag(2, pos2(505.0, 405.0), NAME)];
        let mut d = Declutter::default();
        let mut now = 0.0;
        let mut last = Vec::new();
        for _ in 0..120 {
            last = d.update(&still, SCREEN, &OPTIONS, Vec3::ZERO, now);
            now += 1.0 / 60.0;
        }
        let target = solve(&still, SCREEN, &OPTIONS);
        assert!((last[0] - target[0]).length() < 0.1, "{last:?} {target:?}");
        // the nearer one walks away, a point each frame: the next frame
        // already heads for the new place, a small step of the way
        for step in 1..=60 {
            let walk = [still[0].clone(), tag(2, pos2(505.0 + step as f32, 405.0), NAME)];
            let off = d.update(&walk, SCREEN, &OPTIONS, Vec3::ZERO, now);
            now += 1.0 / 60.0;
            let k = interpolant(1.0 / 60.0, EASE);
            let expected = last[0] + (solve(&walk, SCREEN, &OPTIONS)[0] - last[0]) * k;
            assert!((off[0] - expected).length() < 1e-2, "step {step}: {off:?} {expected:?}");
            assert!((off[0] - last[0]).length() < 2.0, "step {step}: {off:?} {last:?}");
            assert_eq!(off[1], Vec2::ZERO);
            last = off;
        }
    }
}
