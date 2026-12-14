//! A level as the game file draws it, seen from above: its lines, the sector
//! each side of them faces, and the floors. The heights, the light and the
//! textures come from the running game (`moving`), which may have changed
//! them since.

use crate::wad::{Reader, Wad};

pub type Point = [f32; 2];

/// Flags of a line (doomdata.h). One can see past it:
const TWO_SIDED: u16 = 4;
/// Its textures hang from the ceiling, or stand on the floor, instead of
/// following what moves:
const UNPEGGED_TOP: u16 = 8;
const UNPEGGED_BOTTOM: u16 = 16;
/// A child of a node that is a leaf of the tree.
const LEAF: u16 = 0x8000;
/// The corners of the leaves are whole units while their lines are not
/// always: less than this past a line stays.
const SLACK: f32 = 0.6;

#[derive(Clone, Copy, Debug)]
pub struct Line {
    pub from: Point,
    pub to: Point,
    /// Without it the line is a wall, even between two sectors.
    pub two_sided: bool,
    pub unpegged_top: bool,
    pub unpegged_bottom: bool,
    /// The side on the right of the way it goes, then the other one.
    pub sides: [Option<usize>; 2],
}

#[derive(Debug)]
pub struct Level {
    pub lines: Vec<Line>,
    /// The sector each side faces.
    pub sides: Vec<usize>,
    /// For each sector: the lines around it and in it, and which of their
    /// sides faces it.
    pub around: Vec<Vec<(usize, usize)>>,
    /// For each sector: its floor, as convex shapes, counter-clockwise.
    pub floors: Vec<Vec<Vec<Point>>>,
    /// The south-west and the north-east corners.
    pub corners: [Point; 2],
}

struct Node {
    at: Point,
    way: Point,
    children: [u16; 2],
}

fn list<T>(lump: &[u8], size: usize, read: impl Fn(&mut Reader) -> Option<T>) -> Option<Vec<T>> {
    lump.chunks_exact(size).map(|bytes| read(&mut Reader(bytes))).collect()
}

/// What is left of a convex shape on the right of a line through `at`
/// towards `way`, or on its left.
fn cut(shape: &[Point], at: Point, way: Point, right: bool, slack: f32) -> Vec<Point> {
    let length = way[0].hypot(way[1]);
    if length < 1e-6 {
        return shape.to_vec();
    }
    let side = if right { 1.0 } else { -1.0 };
    let depth = |p: Point| ((p[0] - at[0]) * way[1] - (p[1] - at[1]) * way[0]) / length * side;
    if shape.iter().all(|p| depth(*p) >= -slack) {
        return shape.to_vec();
    }
    let mut out = Vec::with_capacity(shape.len() + 1);
    for (i, &a) in shape.iter().enumerate() {
        let b = shape[(i + 1) % shape.len()];
        let (da, db) = (depth(a), depth(b));
        if da >= 0.0 {
            out.push(a);
        }
        if (da < 0.0) != (db < 0.0) {
            let t = da / (da - db);
            out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
        }
    }
    out
}

fn area(shape: &[Point]) -> f32 {
    let Some(&first) = shape.first() else { return 0.0 };
    // (from its own corner: the levels' numbers are large)
    let from = |p: Point| [p[0] - first[0], p[1] - first[1]];
    shape
        .windows(2)
        .map(|pair| {
            let (a, b) = (from(pair[0]), from(pair[1]));
            (a[0] * b[1] - a[1] * b[0]) / 2.0
        })
        .sum()
}

impl Level {
    /// The level of that name ("E1M1", "MAP07").
    pub fn read(wad: &Wad, name: &str) -> Option<Self> {
        let marker = wad.find(name.as_bytes())?;
        let lump = |index: usize, name: &[u8]| wad.name(marker + index).starts_with(name).then(|| wad.lump(marker + index));
        let point = |r: &mut Reader| Some([f32::from(r.i16()?), f32::from(r.i16()?)]);
        let vertices = list(lump(4, b"VERTEXES")?, 4, point)?;
        let vertex = |r: &mut Reader| vertices.get(usize::from(r.u16()?)).copied();
        let sectors = lump(8, b"SECTORS")?.len() / 26;
        let sides = list(lump(3, b"SIDEDEFS")?, 30, |r| {
            r.bytes(28)?;
            Some(usize::from(r.u16()?)).filter(|s| *s < sectors)
        })?;
        let lines = list(lump(2, b"LINEDEFS")?, 14, |r| {
            let (from, to, flags) = (vertex(r)?, vertex(r)?, r.u16()?);
            r.bytes(4)?;
            let mut side = || Some(Some(usize::from(r.u16()?)).filter(|s| *s < sides.len()));
            Some(Line {
                from,
                to,
                two_sided: flags & TWO_SIDED != 0,
                unpegged_top: flags & UNPEGGED_TOP != 0,
                unpegged_bottom: flags & UNPEGGED_BOTTOM != 0,
                sides: [side()?, side()?],
            })
        })?;
        let segs = list(lump(5, b"SEGS")?, 12, |r| {
            let (from, to) = (vertex(r)?, vertex(r)?);
            r.bytes(2)?;
            let (line, side) = (usize::from(r.u16()?), usize::from(r.u16()?));
            let sector = sides[(*lines.get(line)?.sides.get(side)?)?];
            Some((from, to, sector))
        })?;
        let leaves = list(lump(6, b"SSECTORS")?, 4, |r| {
            let (count, first) = (usize::from(r.u16()?), usize::from(r.u16()?));
            segs.get(first..first + count).filter(|s| !s.is_empty())
        })?;
        let nodes = list(lump(7, b"NODES")?, 28, |r| {
            let (at, way) = (point(r)?, point(r)?);
            r.bytes(16)?;
            Some(Node {
                at,
                way,
                children: [r.u16()?, r.u16()?],
            })
        })?;

        let mut corners = [[f32::MAX; 2], [f32::MIN; 2]];
        for p in lines.iter().flat_map(|l| [l.from, l.to]) {
            for axis in 0..2 {
                corners[0][axis] = corners[0][axis].min(p[axis]);
                corners[1][axis] = corners[1][axis].max(p[axis]);
            }
        }
        if lines.is_empty() || corners[0][0] >= corners[1][0] || corners[0][1] >= corners[1][1] {
            return None;
        }

        // each leaf is what its nodes leave of the whole, inside its lines
        let mut floors = vec![Vec::new(); sectors];
        let [low, high] = corners;
        let whole = vec![low, [high[0], low[1]], high, [low[0], high[1]]];
        let root = nodes.len().checked_sub(1).map_or(LEAF, |n| n as u16);
        let mut left = vec![(root, whole)];
        // (a tree broken into a loop, or whose leaves are all the same large
        // one, ends there: a whole one needs a small part of it)
        let mut budget = (nodes.len() + leaves.len() + segs.len()) * 64 + 1024;
        while let Some((child, shape)) = left.pop() {
            budget = budget.checked_sub(shape.len())?;
            if child & LEAF != 0 {
                let segs = leaves.get(usize::from(child & !LEAF))?;
                let mut shape = shape;
                for (from, to, _) in *segs {
                    budget = budget.checked_sub(shape.len() + 1)?;
                    shape = cut(&shape, *from, [to[0] - from[0], to[1] - from[1]], true, SLACK);
                }
                if shape.len() >= 3 && area(&shape) > 0.01 {
                    floors[segs[0].2].push(shape);
                }
                continue;
            }
            let node = nodes.get(usize::from(child))?;
            for (child, right) in node.children.into_iter().zip([true, false]) {
                let part = cut(&shape, node.at, node.way, right, 0.0);
                if part.len() >= 3 {
                    left.push((child, part));
                }
            }
        }

        let mut around = vec![Vec::new(); sectors];
        for (index, line) in lines.iter().enumerate() {
            for (which, side) in line.sides.iter().enumerate() {
                if let Some(side) = side {
                    around[sides[*side]].push((index, which));
                }
            }
        }
        Some(Self {
            lines,
            sides,
            around,
            floors,
            corners,
        })
    }

    /// The sector on one side of a line.
    pub fn sector(&self, line: usize, which: usize) -> Option<usize> {
        self.lines.get(line)?.sides[which].map(|side| self.sides[side])
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::wad::tests::wad;

    fn raw(numbers: &[i32]) -> Vec<u8> {
        numbers.iter().flat_map(|n| (*n as u16).to_le_bytes()).collect()
    }

    /// Two square rooms of 128, the second east of the first, with a line
    /// between them that both see.
    pub(crate) fn lumps() -> Vec<(&'static str, Vec<u8>)> {
        let vertices = [0, 0, 128, 0, 256, 0, 256, 128, 128, 128, 0, 128];
        // clockwise around each room: its sides are on the right
        let walls = [(0, 5, 0), (5, 4, 0), (1, 0, 0), (4, 3, 1), (3, 2, 1), (2, 1, 1)];
        let mut lines = Vec::new();
        let mut segs = Vec::new();
        let mut sides = Vec::new();
        for (i, (from, to, sector)) in walls.into_iter().enumerate() {
            lines.extend([from, to, 1, 0, 0, i as i32, -1]);
            sides.push(sector);
            segs.push([from, to, 0, i as i32, 0, 0]);
        }
        // between them: the first room on its right
        lines.extend([4, 1, 4, 0, 0, 6, 7]);
        sides.extend([0, 1]);
        segs.insert(3, [4, 1, 0, 6, 0, 0]);
        segs.push([1, 4, 0, 6, 1, 0]);
        let sides = sides
            .iter()
            .flat_map(|s| raw(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, *s]))
            .collect();
        // the node goes south along the line between them
        let mut node = vec![128, 128, 0, -128, 0, 0, 0, 0, 0, 0, 0, 0];
        node.extend([0x8000, 0x8001]);
        vec![
            ("E1M1", vec![]),
            ("THINGS", vec![]),
            ("LINEDEFS", raw(&lines)),
            ("SIDEDEFS", sides),
            ("VERTEXES", raw(&vertices)),
            ("SEGS", raw(&segs.concat())),
            ("SSECTORS", raw(&[4, 0, 4, 4])),
            ("NODES", raw(&node)),
            ("SECTORS", vec![0; 52]),
        ]
    }

    #[test]
    fn the_floors_are_the_rooms() {
        let level = Level::read(&wad(&lumps()), "E1M1").expect("a level");
        assert_eq!(level.corners, [[0.0, 0.0], [256.0, 128.0]]);
        for (sector, west) in [(0, 0.0), (1, 128.0)] {
            let [floor] = level.floors[sector].as_slice() else {
                panic!("one shape for room {sector}: {:?}", level.floors[sector]);
            };
            assert!((area(floor) - 128.0 * 128.0).abs() < 1.0, "{floor:?}");
            assert!(floor.iter().all(|p| (west..=west + 128.0).contains(&p[0])), "{floor:?}");
            assert_eq!(level.around[sector].len(), 4);
        }
        assert_eq!(
            (level.sector(6, 0), level.sector(6, 1), level.sector(0, 1)),
            (Some(0), Some(1), None)
        );
    }

    #[test]
    fn a_level_that_does_not_hold_together_is_refused() {
        let whole = lumps();
        assert!(Level::read(&wad(&whole), "E1M2").is_none());
        // each lump with numbers out of the others
        for broken in 1..whole.len() {
            let mut lumps = whole.clone();
            lumps[broken].1.fill(0xfe);
            let _ = Level::read(&wad(&lumps), "E1M1");
            lumps[broken].1.clear();
            let _ = Level::read(&wad(&lumps), "E1M1");
        }
        // a tree that comes back to itself
        let mut lumps = whole;
        let node = &mut lumps[7].1;
        let at = node.len() - 4;
        node[at..].copy_from_slice(&[0, 0, 0, 0]);
        assert!(Level::read(&wad(&lumps), "E1M1").is_none());
    }
}
