//! The table: where the model of the level stands in the world, what its game
//! told last, and the view of who plays from above. Drawn by
//! `scene/doom_table.rs`, for this viewer only.

use crate::camera::track::Pose;
use crate::scene::doom_table::{Extent, Place, player};
use aurora_doom::moving::Moving;
use glam::{Vec2, Vec3};
use std::sync::Arc;
use std::time::Instant;

/// The sizes offered: the longest side of the level (m).
pub const SIZES: [f32; 4] = [2.0, 4.0, 8.0, 16.0];
const DEFAULT_SIZE: f32 = 4.0;
/// Further from the avatar than this, the table is left behind (m).
const LEFT_BEHIND: f32 = 96.0;
/// The game's tics per second.
const TICS: f32 = 35.0;
/// How far the view from above is from the marine, in the level's units:
/// they are 56 tall.
const ZOOM: std::ops::RangeInclusive<f32> = 220.0..=3200.0;
const DEFAULT_ZOOM: f32 = 620.0;
/// Closer than this, the world's near plane cuts the model (m).
const NEAREST: f32 = 0.18;
/// How high the view is, from the ground up (radians).
const HEIGHT: f32 = 0.95;
/// How fast the view turns after the marine (per second).
const FOLLOW: f32 = 11.0;

pub struct Table {
    pub place: Option<Place>,
    /// The game is played from above, not through the marine's eyes.
    pub above: bool,
    /// The table follows the cursor until a click; where it was before.
    placing: Option<Option<Place>>,
    size: f32,
    /// The last two moments of the game, and when the last one came.
    moments: Option<(Arc<Moving>, Arc<Moving>, Instant)>,
    zoom: f32,
    /// The view's own heading, which glides after the marine's.
    heading: Option<f32>,
}

impl Default for Table {
    fn default() -> Self {
        Self {
            place: None,
            above: false,
            placing: None,
            size: DEFAULT_SIZE,
            moments: None,
            zoom: DEFAULT_ZOOM,
            heading: None,
        }
    }
}

/// The shortest way from a heading to another.
fn turn_to(from: f32, to: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    (to - from + PI).rem_euclid(TAU) - PI
}

impl Table {
    pub fn size(&self) -> f32 {
        self.size
    }

    /// Puts the table on this spot, its level's north towards `heading`.
    pub fn put(&mut self, center: Vec3, heading: f32) {
        self.place = Some(Place {
            center,
            turn: heading - std::f32::consts::FRAC_PI_2,
            size: self.size,
        });
    }

    pub fn resize(&mut self, size: f32) {
        self.size = size;
        if let Some(place) = &mut self.place {
            place.size = size;
        }
    }

    /// The table is gone: the game goes on through the marine's eyes.
    pub fn remove(&mut self) {
        self.place = None;
        self.placing = None;
        self.above = false;
        self.moments = None;
    }

    /// The region positions are relative to changed.
    pub fn shift(&mut self, delta: Vec3) {
        for place in [self.place.as_mut(), self.placing.as_mut().and_then(Option::as_mut)]
            .into_iter()
            .flatten()
        {
            place.center += delta;
        }
    }

    pub fn left_behind(&self, avatar: Vec3) -> bool {
        self.place
            .is_some_and(|p| p.center.truncate().distance(avatar.truncate()) > LEFT_BEHIND)
    }

    // ---- placing it with the mouse

    pub fn placing(&self) -> bool {
        self.placing.is_some()
    }

    pub fn start_placing(&mut self) {
        if self.placing.is_none() {
            self.placing = Some(self.place);
        }
    }

    /// Under the cursor now.
    pub fn follow_cursor(&mut self, center: Vec3, heading: f32) {
        match &mut self.place {
            Some(place) => place.center = center,
            None => self.put(center, heading),
        }
    }

    pub fn turn(&mut self, by: f32) {
        if let Some(place) = &mut self.place {
            place.turn = (place.turn + by).rem_euclid(std::f32::consts::TAU);
        }
    }

    /// The table stays where it is, or goes back where it was.
    pub fn stop_placing(&mut self, keep: bool) {
        if let Some(was) = self.placing.take()
            && !keep
        {
            match was {
                Some(was) => self.place = Some(Place { size: self.size, ..was }),
                None => self.remove(),
            }
        }
    }

    // ---- the game

    /// What the game told: `None` outside a level.
    pub fn tell(&mut self, moving: Option<Moving>) {
        self.moments = moving.map(|now| {
            let now = Arc::new(now);
            let before = self
                .moments
                .take()
                .filter(|(last, ..)| (last.episode, last.map) == (now.episode, now.map))
                .map_or_else(|| now.clone(), |(last, ..)| last);
            (now, before, Instant::now())
        });
    }

    /// The game's last two moments and how far between them the model is.
    pub fn moments(&self) -> Option<(&Arc<Moving>, &Arc<Moving>, f32)> {
        self.moments
            .as_ref()
            .map(|(now, before, since)| (now, before, (since.elapsed().as_secs_f32() * TICS).min(1.0)))
    }

    /// The wheel while playing from above: nearer (positive) or further.
    pub fn zoom(&mut self, steps: f32) {
        self.zoom = (self.zoom * 0.88f32.powf(steps)).clamp(*ZOOM.start(), *ZOOM.end());
    }

    /// The view of who plays from above: behind the marine, turning with
    /// them. `None` gives the camera back.
    pub fn view(&mut self, extent: Option<Extent>, fov: f32, dt: f32) -> Option<Pose> {
        let seen = match (self.place, extent, self.moments()) {
            (Some(place), Some(extent), Some((now, before, t))) => Some((extent.scale(&place), player(&extent, &place, now, before, t))),
            _ => None,
        };
        let Some((scale, (at, heading))) = seen else {
            self.heading = None;
            return None;
        };
        let last = self.heading.unwrap_or(heading);
        let heading = last + turn_to(last, heading) * (1.0 - (-FOLLOW * dt).exp());
        self.heading = Some(heading);
        let distance = (self.zoom * scale).max(NEAREST);
        let ahead = Vec2::from_angle(heading).extend(0.0);
        let eye = at - ahead * (distance * HEIGHT.cos()) + Vec3::Z * (distance * HEIGHT.sin());
        // (the marine is in the lower half: what comes is ahead of them)
        let target = at + ahead * (distance * 0.22);
        Some(Pose::from_view(eye, (target - eye).normalize_or(ahead), Vec3::Z, fov))
    }

    /// The camera is given back: the next view starts behind the marine.
    pub fn leave_view(&mut self) {
        self.heading = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moving(map: i32) -> Moving {
        Moving {
            episode: 1,
            map,
            ..Default::default()
        }
    }

    #[test]
    fn a_table_being_placed_goes_back_where_it_was() {
        let mut table = Table::default();
        table.start_placing();
        table.follow_cursor(Vec3::X, 0.0);
        table.stop_placing(false);
        assert_eq!(table.place, None, "it was nowhere");
        table.put(Vec3::Y, 0.0);
        table.start_placing();
        table.follow_cursor(Vec3::X, 0.0);
        table.shift(Vec3::Z);
        table.stop_placing(false);
        assert_eq!(table.place.map(|p| p.center), Some(Vec3::Y + Vec3::Z));
        table.start_placing();
        table.follow_cursor(Vec3::X, 0.0);
        table.stop_placing(true);
        assert_eq!(table.place.map(|p| p.center), Some(Vec3::X));
        assert!(!table.placing() && table.left_behind(Vec3::X * 200.0));
    }

    #[test]
    fn the_model_glides_inside_a_level_only() {
        let mut table = Table::default();
        assert!(table.moments().is_none());
        table.tell(Some(moving(1)));
        table.tell(Some(moving(1)));
        let (now, before) = table.moments().map(|(a, b, _)| (a.clone(), b.clone())).expect("a level");
        assert!(!Arc::ptr_eq(&now, &before));
        table.tell(Some(moving(2)));
        let (now, before, _) = table.moments().expect("the next level");
        assert!(Arc::ptr_eq(now, before), "nothing glides from a level to the next");
        table.tell(None);
        assert!(table.moments().is_none());
    }

    #[test]
    fn the_view_turns_by_the_shortest_way() {
        assert!((turn_to(3.0, -3.0) - (std::f32::consts::TAU - 6.0)).abs() < 1e-5);
        assert!((turn_to(0.2, 0.1) + 0.1).abs() < 1e-6);
        let mut table = Table::default();
        assert!(table.view(None, 1.0, 0.1).is_none());
        table.zoom(1000.0);
        assert_eq!(table.zoom, *ZOOM.start());
        table.zoom(-1000.0);
        assert_eq!(table.zoom, *ZOOM.end());
    }
}
