//! The shapes of a level as a model on a table, in the level's own units:
//! one part for each sector, its floor and the walls that face it. The walls
//! are drawn from inside only, so the model opens on the side it is looked
//! at from; there are no ceilings.
//!
//! The way the textures lie follows the engine (R_StoreWallRange, r_segs.c;
//! R_MapPlane, r_plane.c), so that the model shows the walls of the game.

use crate::level::{Level, Point};
use crate::moving::{Moving, MovingSide};
use std::collections::BTreeMap;

/// How far the model goes on under its lowest floor.
const UNDER: f32 = 24.0;
/// Too low for anyone to pass: a closed door, a window. Its top is closed,
/// so that the wall over it looks whole from above.
const CLOSED: f32 = 56.0;
/// The most corners of a part (its indices are 16 bits).
const MAX_CORNERS: usize = 65_000;

/// What a face shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Cover {
    /// The cut sides of the model.
    Plain,
    Flat(u16),
    Texture(u16),
    /// A texture with holes, seen between two sectors: a grate, a web.
    Grate(u16),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corner {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
}

/// The faces of a part that show the same thing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub cover: Cover,
    pub indices: std::ops::Range<u32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    pub corners: Vec<Corner>,
    pub indices: Vec<u16>,
    pub groups: Vec<Group>,
}

#[derive(Default)]
struct Builder(BTreeMap<Cover, (Vec<Corner>, Vec<u16>)>, usize);

impl Builder {
    /// A convex face, counter-clockwise from the side it is seen from.
    fn face(&mut self, cover: Cover, corners: &[Corner]) {
        if corners.len() < 3 || self.1 + corners.len() > MAX_CORNERS {
            return;
        }
        self.1 += corners.len();
        let (all, indices) = self.0.entry(cover).or_default();
        let first = all.len() as u16;
        all.extend_from_slice(corners);
        for i in 1..corners.len() as u16 - 1 {
            indices.extend([first, first + i, first + i + 1]);
        }
    }

    fn part(self) -> Part {
        let mut part = Part::default();
        for (cover, (corners, indices)) in self.0 {
            let first = part.corners.len() as u16;
            let from = part.indices.len() as u32;
            part.corners.extend(corners);
            part.indices.extend(indices.iter().map(|i| i + first));
            part.groups.push(Group {
                cover,
                indices: from..part.indices.len() as u32,
            });
        }
        part
    }
}

/// A wall as seen by who has it in front: from its left to its right.
#[derive(Clone, Copy)]
struct Wall {
    left: Point,
    right: Point,
    length: f32,
}

impl Wall {
    /// A piece of it between two heights, with a texture whose top is at
    /// `hung`.
    fn face(&self, low: f32, high: f32, hung: f32, along: f32, size: (f32, f32)) -> [Corner; 4] {
        let normal = [
            (self.right[1] - self.left[1]) / self.length,
            (self.left[0] - self.right[0]) / self.length,
            0.0,
        ];
        let corner = |p: Point, u: f32, z: f32| Corner {
            position: [p[0], p[1], z],
            normal,
            uv: [(along + u) / size.0, (hung - z) / size.1],
        };
        [
            corner(self.left, 0.0, low),
            corner(self.right, self.length, low),
            corner(self.right, self.length, high),
            corner(self.left, 0.0, high),
        ]
    }
}

/// The height of the model's underside.
pub fn underside(moving: &Moving) -> f32 {
    moving.sectors.iter().map(|s| s.floor).fold(f32::MAX, f32::min).min(1e6) - UNDER
}

/// The sectors whose part is not the same for `now` as for `before`.
pub fn changed(level: &Level, before: &Moving, now: &Moving) -> Vec<usize> {
    let mut changed = vec![false; level.around.len()];
    for (index, (a, b)) in before.sectors.iter().zip(&now.sectors).enumerate() {
        // (its light is the business of who draws it)
        if (a.floor, a.ceiling, a.floor_flat, a.ceiling_flat) == (b.floor, b.ceiling, b.floor_flat, b.ceiling_flat) {
            continue;
        }
        for &(line, which) in level.around.get(index).into_iter().flatten() {
            for sector in [level.sector(line, which), level.sector(line, 1 - which)].into_iter().flatten() {
                changed[sector] = true;
            }
        }
    }
    for (side, (a, b)) in before.sides.iter().zip(&now.sides).enumerate() {
        if a != b
            && let Some(sector) = level.sides.get(side)
        {
            changed[*sector] = true;
        }
    }
    (0..changed.len()).filter(|i| changed[*i]).collect()
}

/// The floor of a sector and the walls that face it. `size` is that of a
/// texture. Empty when the game does not know that sector.
pub fn part(level: &Level, moving: &Moving, sector: usize, under: f32, size: impl Fn(u16) -> Option<(f32, f32)>) -> Part {
    let mut out = Builder::default();
    let (Some(own), Some(around), Some(floors)) = (moving.sectors.get(sector), level.around.get(sector), level.floors.get(sector)) else {
        return Part::default();
    };
    let level_face = |shape: &[Point], z: f32| -> Vec<Corner> {
        shape
            .iter()
            .map(|p| Corner {
                position: [p[0], p[1], z],
                normal: [0.0, 0.0, 1.0],
                uv: [p[0] / 64.0, -p[1] / 64.0],
            })
            .collect()
    };
    for shape in floors {
        out.face(Cover::Flat(own.floor_flat), &level_face(shape, own.floor));
    }

    let mut lintel: Option<f32> = None;
    for &(index, which) in around {
        let line = &level.lines[index];
        let Some(side) = line.sides[which].and_then(|s| moving.sides.get(s)) else {
            continue;
        };
        let (left, right) = if which == 0 { (line.from, line.to) } else { (line.to, line.from) };
        let length = (right[0] - left[0]).hypot(right[1] - left[1]);
        if length < 1e-3 {
            continue;
        }
        let wall = Wall { left, right, length };
        let MovingSide { offset, row, .. } = *side;
        let cover = |out: &mut Builder, texture: u16, grate: bool, low: f32, high: f32, hung: &dyn Fn(f32) -> f32| {
            if texture == 0 || high <= low {
                return;
            }
            let Some(size) = size(texture) else { return };
            let hung = hung(size.1) + row;
            // a grate is hung once, the others go on
            let (low, high) = if grate {
                (low.max(hung - size.1), high.min(hung))
            } else {
                (low, high)
            };
            if high > low {
                let kind = if grate { Cover::Grate(texture) } else { Cover::Texture(texture) };
                out.face(kind, &wall.face(low, high, hung, offset, size));
            }
        };
        let other = level.sector(index, 1 - which).filter(|_| line.two_sided);
        let Some(other) = other.and_then(|s| moving.sectors.get(s)) else {
            cover(&mut out, side.middle, false, own.floor, own.ceiling, &|height| {
                if line.unpegged_bottom { own.floor + height } else { own.ceiling }
            });
            // the ground under the floor, seen from outside the level
            let outside = Wall {
                left: right,
                right: left,
                length,
            };
            out.face(Cover::Plain, &outside.face(under, own.floor, 0.0, 0.0, (64.0, 64.0)));
            continue;
        };
        // two sectors under the same sky: nothing hangs between them
        let open = own.ceiling_flat == moving.sky && other.ceiling_flat == moving.sky;
        let ceiling = if open { other.ceiling } else { own.ceiling };
        if other.ceiling > own.ceiling {
            lintel = Some(lintel.map_or(other.ceiling, |l| l.min(other.ceiling)));
        }
        if !open {
            cover(&mut out, side.top, false, other.ceiling.max(own.floor), own.ceiling, &|height| {
                if line.unpegged_top { own.ceiling } else { other.ceiling + height }
            });
        }
        cover(&mut out, side.bottom, false, own.floor, other.floor.min(own.ceiling), &|_| {
            if line.unpegged_bottom { ceiling } else { other.floor }
        });
        let (low, high) = (own.floor.max(other.floor), own.ceiling.min(other.ceiling));
        cover(&mut out, side.middle, true, low, high, &|height| {
            if line.unpegged_bottom { low + height } else { high }
        });
    }
    if let Some(lintel) = lintel.filter(|_| own.ceiling - own.floor < CLOSED && own.ceiling_flat != moving.sky) {
        for shape in floors {
            out.face(Cover::Plain, &level_face(shape, lintel));
        }
    }
    out.part()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::moving::MovingSector;
    use crate::wad::tests::wad;

    fn level() -> Level {
        Level::read(&wad(&crate::level::tests::lumps()), "E1M1").expect("the two rooms")
    }

    /// The second room is a step of 24 up, and lower under its ceiling.
    fn moving() -> Moving {
        let sector = |floor, ceiling| MovingSector {
            floor,
            ceiling,
            floor_flat: 3,
            ceiling_flat: 4,
            light: 200,
        };
        let wall = MovingSide {
            middle: 1,
            ..Default::default()
        };
        let mut sides = vec![wall; 6];
        sides.push(MovingSide {
            top: 2,
            bottom: 5,
            ..Default::default()
        });
        sides.push(MovingSide::default());
        Moving {
            sky: 99,
            sectors: vec![sector(0.0, 128.0), sector(24.0, 96.0)],
            sides,
            ..Default::default()
        }
    }

    fn build(moving: &Moving, sector: usize) -> Part {
        part(&level(), moving, sector, underside(moving), |_| Some((64.0, 128.0)))
    }

    fn heights(part: &Part, cover: Cover) -> Option<(f32, f32)> {
        let group = part.groups.iter().find(|g| g.cover == cover)?;
        let z = part.indices[group.indices.start as usize..group.indices.end as usize]
            .iter()
            .map(|i| part.corners[usize::from(*i)].position[2]);
        Some((z.clone().fold(f32::MAX, f32::min), z.fold(f32::MIN, f32::max)))
    }

    #[test]
    fn a_room_has_its_floor_its_walls_and_the_steps_out_of_it() {
        let moving = moving();
        let room = build(&moving, 0);
        assert_eq!(heights(&room, Cover::Flat(3)), Some((0.0, 0.0)));
        assert_eq!(heights(&room, Cover::Texture(1)), Some((0.0, 128.0)));
        assert_eq!(heights(&room, Cover::Texture(5)), Some((0.0, 24.0)), "the step up");
        assert_eq!(heights(&room, Cover::Texture(2)), Some((96.0, 128.0)), "over the opening");
        assert_eq!(heights(&room, Cover::Plain), Some((-24.0, 0.0)), "the ground under it");
        let other = build(&moving, 1);
        assert_eq!(heights(&other, Cover::Texture(1)), Some((24.0, 96.0)));
        assert_eq!(build(&moving, 7), Part::default());
    }

    #[test]
    fn every_face_is_seen_from_the_side_it_faces() {
        for sector in 0..2 {
            let part = build(&moving(), sector);
            for t in part.indices.as_chunks::<3>().0 {
                let [a, b, c] = t.map(|i| part.corners[usize::from(i)]);
                let (u, v) = (
                    std::array::from_fn::<f32, 3, _>(|i| b.position[i] - a.position[i]),
                    std::array::from_fn::<f32, 3, _>(|i| c.position[i] - a.position[i]),
                );
                let turn = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                let same: f32 = (0..3).map(|i| turn[i] * a.normal[i]).sum();
                assert!(same > 0.0, "{a:?}");
            }
            // the walls of a room look into it
            let middle = [64.0 + 128.0 * sector as f32, 64.0];
            for group in part.groups.iter().filter(|g| matches!(g.cover, Cover::Texture(_))) {
                for i in &part.indices[group.indices.start as usize..group.indices.end as usize] {
                    let c = part.corners[usize::from(*i)];
                    assert!((middle[0] - c.position[0]) * c.normal[0] + (middle[1] - c.position[1]) * c.normal[1] > 0.0);
                }
            }
        }
    }

    #[test]
    fn a_closed_door_is_closed_from_above_and_the_sky_hangs_nothing() {
        let mut door = moving();
        door.sectors[1].ceiling = 24.0;
        let shut = build(&door, 1);
        assert_eq!(heights(&shut, Cover::Plain).map(|h| h.1), Some(128.0), "up to the room's ceiling");
        assert_eq!(heights(&build(&door, 0), Cover::Texture(2)), Some((24.0, 128.0)), "the door itself");

        let mut outside = moving();
        for sector in &mut outside.sectors {
            sector.ceiling_flat = outside.sky;
        }
        assert_eq!(heights(&build(&outside, 0), Cover::Texture(2)), None);
    }

    #[test]
    fn the_textures_lie_as_in_the_game() {
        let part = build(&moving(), 0);
        // hung from the ceiling at 128, 128 high: its top there, its bottom
        // on the floor
        let wall = part.groups.iter().find(|g| g.cover == Cover::Texture(1)).expect("the walls");
        for i in &part.indices[wall.indices.start as usize..wall.indices.end as usize] {
            let c = part.corners[usize::from(*i)];
            assert!((c.uv[1] - (128.0 - c.position[2]) / 128.0).abs() < 1e-6);
            assert!((0.0..=2.0).contains(&c.uv[0]), "a wall of 128 shows a width of 64 twice");
        }
    }

    #[test]
    fn a_door_that_moves_changes_the_rooms_around_it_only() {
        let before = moving();
        let mut now = before.clone();
        now.sectors[1].light = 10;
        assert!(changed(&level(), &before, &now).is_empty(), "its light moves nothing");
        now.sides[0].middle = 9;
        assert_eq!(changed(&level(), &before, &now), [0], "a switch");
        now.sectors[1].ceiling = 90.0;
        assert_eq!(changed(&level(), &before, &now), [0, 1]);
    }
}
