//! Where the resident we follow has walked: places on the ground, half a
//! metre apart, for the walls they went round and we would walk into.

use glam::Vec3;
use std::collections::VecDeque;

/// Between two places kept.
const SPACING: f32 = 0.5;
/// Places kept: 100 m of walk.
const MAX_PLACES: usize = 200;
/// A move this long between two looks is a teleport or a lift, not steps.
const JUMP: f32 = 5.0;

/// What is seen of the leader in a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Leader {
    /// The floor under their feet.
    Grounded(Vec3),
    /// In the air for a moment (a jump, a fall), or not known yet.
    Airborne,
    /// Flying, seated or gone: no way on foot from here.
    Away,
}

#[derive(Clone, Debug, Default)]
pub struct Trail {
    places: VecDeque<Vec3>,
    last: Option<Vec3>,
}

impl Trail {
    pub fn observe(&mut self, leader: Leader) {
        let p = match leader {
            Leader::Grounded(p) if p.is_finite() => p,
            Leader::Airborne => return,
            _ => return self.clear(),
        };
        if self.last.is_some_and(|last| last.distance(p) > JUMP) {
            self.clear();
        }
        self.last = Some(p);
        if self.places.back().is_none_or(|b| b.distance(p) >= SPACING) {
            if self.places.len() == MAX_PLACES {
                self.places.pop_front();
            }
            self.places.push_back(p);
        }
    }

    pub fn clear(&mut self) {
        self.places.clear();
        self.last = None;
    }

    pub fn shift(&mut self, delta: Vec3) {
        for p in self.places.iter_mut().chain(&mut self.last) {
            *p += delta;
        }
    }

    /// The places, the latest last.
    pub fn places(&self) -> impl ExactSizeIterator<Item = Vec3> + '_ {
        self.places.iter().copied()
    }
}
