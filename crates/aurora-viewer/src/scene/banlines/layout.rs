// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/llglsandbox.cpp, llinventory/llparcel.h,
//   newview/llviewerparcelmgr.cpp, newview/llviewerparcelmgr.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Where the wall of the parcel the agent may not enter stands, and what it
//! is made of: pure geometry, drawn by `banlines.rs`.
//!
//! The rules are Firestorm's (LLViewerParcelMgr): the wall follows the
//! borders of the collision parcel (writeSegmentsFromBitmap), 0.1 m off them
//! (renderOneSegment), from the ground to BAN_HEIGHT when the agent is
//! banned or the region blocks fly-over, to PARCEL_HEIGHT otherwise
//! (renderCollisionSegments), and it is told by the agent's place, not the
//! camera's.
//!
//! The look is Aurora's own (decided by the human, 2026-12-11), in place of
//! the stripes of world/NoEntryLines.png and NoEntryPassLines.png:
//!
//! - a grid of 1 m cells, fixed in the world, lit in a bubble around the
//!   avatar's chest: it follows the avatar up the wall, in the sky too;
//! - a ribbon at the avatar's waist with the reason's icon and words, read
//!   from the camera's side;
//! - a line of light on the ground along the border, which shows as far as
//!   Firestorm's stripes do (13 m).
//!
//! Every fade is drawn by a picture, so that no piece shows a step. A piece
//! fixed in the world along one axis (a grid line) takes the fade of that
//! axis in its alpha and the other's in its picture: the bubble is a
//! Gaussian, the one bell that is the product of its two axes.

use glam::Vec3;

/// PARCEL_GRID_STEP_METERS.
pub const STEP: f32 = 4.0;
/// BAN_HEIGHT / PARCEL_HEIGHT (llparcel.h).
pub const BAN_HEIGHT: f32 = 5000.0;
pub const PARCEL_HEIGHT: f32 = 50.0;
/// renderCollisionSegments draws the wall 0.1 m north-east of the border
/// ("avoid Z fighting" with the property lines).
const SHIFT: f32 = 0.1;

/// How far from the wall the avatar still lights the grid and the ribbon.
pub const REACH: f32 = 7.5;
/// The ground line shows up to there (MAX_DIST_SQ of renderCollisionSegments
/// is 13 m squared), and no further than `GROUND_HALF` along the wall.
pub const GROUND_REACH: f32 = 13.0;
const GROUND_HALF: f32 = 11.0;
/// Full within 3 m, gone at `GROUND_REACH`.
const GROUND_NEAR: f32 = 1.3;
const GROUND_FADE: f32 = 10.0;
/// The avatar's chest and feet from its centre (the agent's position).
const CHEST: f32 = 0.25;
const FEET: f32 = 0.95;
/// The bubble's bell: exp(-(BELL * r / radius)^2), under 1 % at its edge.
const BELL: f32 = 2.2;

/// Half the width of the quad of a grid line: the picture keeps the middle
/// half, a stroke 3.5 cm wide.
const LINE_HALF: f32 = 0.035;
/// Half the side of the cross at each crossing of the grid.
const NODE_HALF: f32 = 0.105;
const FILL_ALPHA: f32 = 0.06;
const LINE_ALPHA: f32 = 0.42;
const NODE_ALPHA: f32 = 0.95;
/// The wall's top edge, where the avatar may fly over it.
const TOP_ALPHA: f32 = 0.8;
/// Pieces fainter than this are left out (the shader drops what is under
/// 0.004).
const FAINT: f32 = 0.006;
const NODE_FAINT: f32 = 0.03;

/// The pulse: a ring that leaves the avatar's chest, 1.1 m a second, and
/// fades out at 5 m. The picture holds the ring at `RING_AT` of its half.
const RING_SPEED: f32 = 1.1;
const RING_REACH: f32 = 5.0;
pub const RING_AT: f32 = 0.8;
const RING_ALPHA: f32 = 0.6;

/// The ribbon: from the avatar's centre up.
pub const RIBBON_TALL: f32 = 0.55;
/// The ribbon's picture keeps 14 sixteenths of its quad's height.
pub const PLATEAU_MARGIN: f32 = 1.0 / 16.0;
const BAND_ALPHA: f32 = 0.94;
const EDGE_ALPHA: f32 = 0.6;
/// Half the height of the quad of the ribbon's edge lines (2.7 cm shown).
const EDGE_HALF: f32 = 0.0155;
const INK_ALPHA: f32 = 0.92;
/// The labels follow each other every 4.4 m at least, a longer one with
/// this much room after it, and drift 10 cm a second.
const LABEL_PERIOD: f32 = 4.4;
const LABEL_GAP: f32 = 1.4;
const LABEL_DRIFT: f32 = 0.1;

/// The ground glow: from 0.1 m under the ground to 0.8 m over it.
pub const GLOW_UNDER: f32 = 0.1;
pub const GLOW_TALL: f32 = 0.8;
const GLOW_ALPHA: f32 = 0.55;
const GROUND_LINE_ALPHA: f32 = 0.95;

/// What sets the pieces of one wall apart for the renderer: each kind
/// stands this much nearer the camera than the one under it, and is sorted
/// this much nearer.
const LAYER_GAP: f32 = 0.005;
const SORT_GAP: f32 = 0.02;

mod layer {
    pub const FILL: u8 = 0;
    pub const GLOW: u8 = 1;
    pub const LINE: u8 = 2;
    pub const NODE: u8 = 3;
    pub const RING: u8 = 4;
    pub const BAND: u8 = 5;
    pub const EDGE: u8 = 6;
    pub const LABEL: u8 = 7;
}

/// Why the parcel refuses the agent (LLViewerParcelMgr::mCollisionBanned,
/// BA_*). renderCollisionSegments has two looks: the pass image when the
/// parcel sells passes and the agent is only missing from its access list,
/// the blocked image for the rest. Aurora tells the four cases apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Reason {
    Banned,
    Group,
    List,
    Pass,
}

impl Reason {
    /// `kind`: 1 banned, 2 not in the group, 3 not on the access list;
    /// `use_pass`: PF_USE_PASS_LIST.
    pub fn of(kind: u8, use_pass: bool) -> Self {
        match kind {
            1 => Self::Banned,
            2 => Self::Group,
            _ if use_pass => Self::Pass,
            _ => Self::List,
        }
    }
}

/// The pictures the pieces are drawn with (`art.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Art {
    /// The bubble's bell, round.
    Bubble,
    /// A stroke: soft across (s), the bubble's bell along (t).
    Line,
    /// The ribbon: its edges across (s), flat then fading along (t).
    Plateau,
    Ring,
    /// The cross of a crossing.
    Node,
    /// The ground glow: its height (s, the ground first), the bell along (t).
    Glow,
    /// The reason's icon and words; its coordinates are shares of the label.
    Label,
}

/// The color of a piece, of the reason's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tint {
    Main,
    Light,
    White,
    Ink,
}

/// One textured quad of the wall, in region coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub origin: Vec3,
    /// The quad's edges from `origin`: along the first the picture's `s`
    /// goes from `st[0]` to `st[2]`, along the second its `t` (0 is the
    /// picture's top row) from `st[1]` to `st[3]`.
    pub edges: [Vec3; 2],
    pub art: Art,
    pub st: [f32; 4],
    pub tint: Tint,
    pub alpha: f32,
    /// The point the piece is sorted by among the blended faces: one per
    /// wall, nearer the camera for the pieces drawn over the others.
    pub sort: Vec3,
    /// Its number for the order-independent transparency: the same from
    /// frame to frame, whatever else shows.
    pub tie: u32,
}

/// What the wall is worked out from.
pub struct View<'a> {
    /// Whether the 4 m cell (x, y) of the region is in the collision
    /// parcel.
    pub cell: &'a dyn Fn(i32, i32) -> bool,
    /// Cells per edge of the region.
    pub per_edge: i32,
    /// The terrain's height at a point of the region.
    pub ground: &'a dyn Fn(f32, f32) -> f32,
    /// The wall's height over the ground (`BAN_HEIGHT` or `PARCEL_HEIGHT`).
    pub height: f32,
    /// The agent (the avatar's centre) and the camera, in the region.
    pub me: Vec3,
    pub eye: Vec3,
    /// Seconds, for the pulse and the labels' drift; `None` keeps them
    /// still (reduced motion).
    pub time: Option<f32>,
    /// The width of the ribbon's label once it is drawn, in metres.
    pub label: Option<f32>,
}

/// The bubble's bell at `rho` (0 its centre, 1 its edge).
pub fn bell(rho: f32) -> f32 {
    (-(BELL * rho) * (BELL * rho)).exp()
}

/// A straight stretch of the parcel's border near the agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Run {
    /// Along x (the south side of a row of cells), or along y (the west
    /// side of a column).
    south: bool,
    /// The row or the column: the border is at `line * STEP`.
    line: i32,
    /// Its first cell along the border and the one after its last.
    from: i32,
    to: i32,
}

/// The borders between the cells of the collision parcel and the others
/// (LLViewerParcelMgr::writeSegmentsFromBitmap), within `GROUND_REACH` of
/// the agent, each straight stretch in one piece.
fn runs(view: &View) -> Vec<Run> {
    let n = view.per_edge;
    let cell = |x: i32, y: i32| x >= 0 && y >= 0 && x < n && y < n && (view.cell)(x, y);
    let low = |v: f32| (((v - GROUND_REACH) / STEP).floor() as i32).max(0);
    let high = |v: f32| (((v + GROUND_REACH) / STEP).ceil() as i32).min(n);
    let mut out = Vec::new();
    for south in [true, false] {
        let (along, across) = if south { (view.me.x, view.me.y) } else { (view.me.y, view.me.x) };
        let (from, to) = (low(along), high(along));
        for line in low(across)..=high(across) {
            let mut open = None;
            // (`to` only closes the stretch that reaches it)
            for at in from..=to {
                let border = at < to
                    && if south {
                        cell(at, line) != cell(at, line - 1)
                    } else {
                        cell(line, at) != cell(line - 1, at)
                    };
                match (border, open) {
                    (true, None) => open = Some(at),
                    (false, Some(first)) => {
                        out.push(Run {
                            south,
                            line,
                            from: first,
                            to: at,
                        });
                        open = None;
                    }
                    _ => {}
                }
            }
        }
    }
    out
}

/// A quad of a wall, in the wall's own frame: `u` along the border, `z` up.
struct Quad {
    u: [f32; 2],
    z: [f32; 2],
    /// How much higher the quad stands at `u[1]` than at `u[0]` (the ground
    /// pieces follow the terrain).
    rise: f32,
    /// The picture's `t` runs along the border and its `s` up, instead of
    /// `s` along the border and `t` up.
    turned: bool,
    /// The picture's coordinate at `u[0]` and `u[1]`, at `z[0]` and `z[1]`.
    along: [f32; 2],
    up: [f32; 2],
    art: Art,
    tint: Tint,
    alpha: f32,
    layer: u8,
    tie: u32,
}

/// One run with what places its pieces.
struct Wall<'a> {
    run: Run,
    /// The wall's place across, and which side of it the camera is on.
    fixed: f32,
    side: f32,
    sort: Vec3,
    eye: Vec3,
    out: &'a mut Vec<Piece>,
}

impl Wall<'_> {
    fn point(&self, u: f32, z: f32, layer: u8) -> Vec3 {
        let across = self.fixed + self.side * f32::from(layer) * LAYER_GAP;
        if self.run.south {
            Vec3::new(u, across, z)
        } else {
            Vec3::new(across, u, z)
        }
    }

    /// The number of a piece: its kind, its run, and its place on the run
    /// (a metre or a cell of the region along it, a metre up).
    fn tie(&self, kind: u32, along: i32, up: i32) -> u32 {
        let run = ((self.run.line as u32 & 0x3ff) << 1) | u32::from(self.run.south);
        ((kind & 0xf) << 28) | (run << 17) | ((along as u32 & 0x1ff) << 8) | (up as u32 & 0xff)
    }

    fn push(&mut self, q: Quad) {
        let axis = if self.run.south { Vec3::X } else { Vec3::Y };
        let along = axis * (q.u[1] - q.u[0]) + Vec3::Z * q.rise;
        let up = Vec3::Z * (q.z[1] - q.z[0]);
        let (edges, st) = if q.turned {
            ([up, along], [q.up[0], q.along[0], q.up[1], q.along[1]])
        } else {
            ([along, up], [q.along[0], q.up[0], q.along[1], q.up[1]])
        };
        self.out.push(Piece {
            origin: self.point(q.u[0], q.z[0], q.layer),
            edges,
            art: q.art,
            st,
            tint: q.tint,
            alpha: q.alpha,
            sort: self.sort + (self.eye - self.sort).normalize_or_zero() * (f32::from(q.layer) * SORT_GAP),
            tie: q.tie,
        });
    }
}

/// The pieces of the wall for this frame, the ones under the others first.
pub fn pieces(view: &View) -> Vec<Piece> {
    let mut out = Vec::new();
    for run in runs(view) {
        stretch(view, run, &mut out);
    }
    out
}

/// The pieces of one straight stretch of the wall.
fn stretch(view: &View, run: Run, out: &mut Vec<Piece>) {
    let (me_u, me_across, eye_u, eye_across) = if run.south {
        (view.me.x, view.me.y, view.eye.x, view.eye.y)
    } else {
        (view.me.y, view.me.x, view.eye.y, view.eye.x)
    };
    let (start, end) = (run.from as f32 * STEP + SHIFT, run.to as f32 * STEP + SHIFT);
    let fixed = run.line as f32 * STEP + SHIFT;
    let depth = (me_across - fixed).abs();
    // the terrain under the wall (the border itself, not the shifted wall)
    let ground = |u: f32| {
        if run.south {
            (view.ground)(u - SHIFT, fixed - SHIFT)
        } else {
            (view.ground)(fixed - SHIFT, u - SHIFT)
        }
    };
    // One top for the stretch: the ground where the agent meets it, plus
    // the height. (renderOneSegment tops each 4 m at its higher end's: the
    // steps of a slope, some 50 m up or more, are not drawn.)
    let base = ground(me_u.clamp(start, end));
    let top = base + view.height;
    let mut wall = Wall {
        run,
        fixed,
        side: if eye_across < fixed { -1.0 } else { 1.0 },
        sort: Vec3::ZERO,
        eye: view.eye,
        out,
    };
    wall.sort = wall.point(eye_u.clamp(start, end), view.eye.z.clamp(base, top), 0);

    // --- the ground: a glow and a line that follow the terrain, each 4 m
    let feet = view.me.z - FEET;
    let along_ground = |u: f32| 0.5 + (u - me_u) / (2.0 * GROUND_HALF);
    for cell in run.from..run.to {
        let (a, b) = (cell as f32 * STEP + SHIFT, (cell + 1) as f32 * STEP + SHIFT);
        let (from, to) = (a.max(me_u - GROUND_HALF), b.min(me_u + GROUND_HALF));
        if from >= to {
            continue;
        }
        let (za, zb) = (ground(a), ground(b));
        let at = |u: f32| za + (zb - za) * (u - a) / STEP;
        let (z, rise) = (at(from), at(to) - at(from));
        let away = (depth * depth + (feet - (z + 0.5 * rise)).powi(2)).sqrt();
        let near = (GROUND_NEAR - away / GROUND_FADE).clamp(0.0, 1.0);
        if near * GLOW_ALPHA < FAINT {
            continue;
        }
        let along = [along_ground(from), along_ground(to)];
        wall.push(Quad {
            u: [from, to],
            z: [z - GLOW_UNDER, z + GLOW_TALL],
            rise,
            turned: true,
            along,
            up: [0.0, 1.0],
            art: Art::Glow,
            tint: Tint::Main,
            alpha: GLOW_ALPHA * near,
            layer: layer::GLOW,
            tie: wall.tie(0, cell, 0),
        });
        wall.push(Quad {
            u: [from, to],
            z: [z + 0.01, z + 0.11],
            rise,
            turned: true,
            along,
            up: [0.0, 1.0],
            art: Art::Line,
            tint: Tint::Light,
            alpha: GROUND_LINE_ALPHA * near,
            layer: layer::LINE,
            tie: wall.tie(1, cell, 0),
        });
    }

    // --- the bubble around the avatar's chest
    if depth >= REACH {
        return;
    }
    let radius = (REACH * REACH - depth * depth).sqrt();
    let strength = (1.2 - depth / REACH).clamp(0.0, 1.0);
    let (uc, zc) = (me_u, view.me.z + CHEST);
    let (u0, u1) = (start.max(uc - radius), end.min(uc + radius));
    let (z0, z1) = (zc - radius, top.min(zc + radius));
    if radius < 0.5 || u0 >= u1 || z0 >= z1 {
        return;
    }
    // the bubble's picture: s along the border, t down
    let s = |u: f32| 0.5 + (u - uc) / (2.0 * radius);
    let t = |z: f32| 0.5 - (z - zc) / (2.0 * radius);
    wall.push(Quad {
        u: [u0, u1],
        z: [z0, z1],
        rise: 0.0,
        turned: false,
        along: [s(u0), s(u1)],
        up: [t(z0), t(z1)],
        art: Art::Bubble,
        tint: Tint::Main,
        alpha: FILL_ALPHA * strength,
        layer: layer::FILL,
        tie: wall.tie(2, run.from, 0),
    });

    // the grid: a line each metre from the stretch's start, and each metre
    // of altitude
    let columns = (u0 - start).ceil() as i32..=(u1 - start).floor() as i32;
    let rows = z0.ceil() as i32..=z1.floor() as i32;
    let metre = |k: i32| run.from * STEP as i32 + k;
    for k in columns.clone() {
        let u = start + k as f32;
        let alpha = LINE_ALPHA * strength * bell((u - uc) / radius);
        if alpha < FAINT {
            continue;
        }
        wall.push(Quad {
            u: [u - LINE_HALF, u + LINE_HALF],
            z: [z0, z1],
            rise: 0.0,
            turned: false,
            along: [0.0, 1.0],
            up: [t(z0), t(z1)],
            art: Art::Line,
            tint: Tint::Main,
            alpha,
            layer: layer::LINE,
            tie: wall.tie(3, metre(k), 0),
        });
    }
    for j in rows.clone() {
        let z = j as f32;
        let alpha = LINE_ALPHA * strength * bell((z - zc) / radius);
        // (the top edge is drawn below, inside the wall)
        if alpha < FAINT || z + LINE_HALF > top {
            continue;
        }
        wall.push(Quad {
            u: [u0, u1],
            z: [z - LINE_HALF, z + LINE_HALF],
            rise: 0.0,
            turned: true,
            along: [s(u0), s(u1)],
            up: [0.0, 1.0],
            art: Art::Line,
            tint: Tint::Main,
            alpha,
            layer: layer::LINE,
            tie: wall.tie(4, run.from, j),
        });
    }
    // the wall's top edge, when the bubble reaches it
    if z1 >= top {
        let alpha = TOP_ALPHA * strength * bell((top - zc) / radius);
        if alpha >= FAINT {
            wall.push(Quad {
                u: [u0, u1],
                z: [top - 4.0 * LINE_HALF, top],
                rise: 0.0,
                turned: true,
                along: [s(u0), s(u1)],
                up: [0.0, 1.0],
                art: Art::Line,
                tint: Tint::Light,
                alpha,
                layer: layer::LINE,
                tie: wall.tie(5, run.from, 0),
            });
        }
    }
    for k in columns {
        let u = start + k as f32;
        for j in rows.clone() {
            let z = j as f32;
            let alpha = NODE_ALPHA * strength * bell((u - uc).hypot(z - zc) / radius);
            if alpha < NODE_FAINT || z + NODE_HALF > top {
                continue;
            }
            wall.push(Quad {
                u: [u - NODE_HALF, u + NODE_HALF],
                z: [z - NODE_HALF, z + NODE_HALF],
                rise: 0.0,
                turned: false,
                along: [0.0, 1.0],
                up: [0.0, 1.0],
                art: Art::Node,
                tint: Tint::Light,
                alpha,
                layer: layer::NODE,
                tie: wall.tie(6, metre(k), j),
            });
        }
    }

    // the pulse
    if let Some(time) = view.time {
        let ring = (time * RING_SPEED).rem_euclid(RING_REACH);
        let alpha = RING_ALPHA * (1.0 - ring / RING_REACH) * strength * bell(ring / radius);
        let half = ring / RING_AT;
        let (ru0, ru1) = (u0.max(uc - half), u1.min(uc + half));
        let (rz0, rz1) = (z0.max(zc - half), z1.min(zc + half));
        if ring > 0.1 && alpha >= FAINT && ru0 < ru1 && rz0 < rz1 {
            wall.push(Quad {
                u: [ru0, ru1],
                z: [rz0, rz1],
                rise: 0.0,
                turned: false,
                along: [0.5 + (ru0 - uc) / (2.0 * half), 0.5 + (ru1 - uc) / (2.0 * half)],
                up: [0.5 - (rz0 - zc) / (2.0 * half), 0.5 - (rz1 - zc) / (2.0 * half)],
                art: Art::Ring,
                tint: Tint::Main,
                alpha,
                layer: layer::RING,
                tie: wall.tie(7, run.from, 0),
            });
        }
    }

    // --- the ribbon, whole under the wall's top or not at all
    let (low, high) = (view.me.z, view.me.z + RIBBON_TALL);
    if high > top {
        return;
    }
    let along = [s(u0), s(u1)];
    let margin = RIBBON_TALL * PLATEAU_MARGIN / (1.0 - 2.0 * PLATEAU_MARGIN);
    wall.push(Quad {
        u: [u0, u1],
        z: [low - margin, high + margin],
        rise: 0.0,
        turned: true,
        along,
        up: [0.0, 1.0],
        art: Art::Plateau,
        tint: Tint::Main,
        alpha: BAND_ALPHA * strength,
        layer: layer::BAND,
        tie: wall.tie(8, run.from, 0),
    });
    for (edge, z) in [low, high].into_iter().enumerate() {
        wall.push(Quad {
            u: [u0, u1],
            z: [z - EDGE_HALF, z + EDGE_HALF],
            rise: 0.0,
            turned: true,
            along,
            up: [0.0, 1.0],
            art: Art::Plateau,
            tint: Tint::White,
            alpha: EDGE_ALPHA * strength,
            layer: layer::EDGE,
            tie: wall.tie(9, run.from, edge as i32),
        });
    }
    let Some(width) = view.label.filter(|w| *w > 0.0) else {
        return;
    };
    let period = LABEL_PERIOD.max(width + LABEL_GAP);
    let drift = view.time.map_or(0.0, |time| (time * LABEL_DRIFT).rem_euclid(period));
    // The words run to the right of who reads them: facing north, x grows
    // to the right; facing east, y grows to the left.
    let mirrored = if run.south { wall.side > 0.0 } else { wall.side < 0.0 };
    let first = ((u0 - width - drift) / period).floor() as i32;
    let last = ((u1 - drift) / period).floor() as i32;
    for k in first..=last {
        let at = k as f32 * period + drift;
        let (from, to) = (at.max(u0), (at + width).min(u1));
        if from >= to {
            continue;
        }
        // each label fades as one, by its middle
        let middle = at + 0.5 * width;
        let alpha = (strength * (1.0 - (middle - uc).abs() / radius).max(0.0) * 1.5).min(1.0) * INK_ALPHA;
        if alpha < NODE_FAINT {
            continue;
        }
        let share = |u: f32| {
            let x = (u - at) / width;
            if mirrored { 1.0 - x } else { x }
        };
        wall.push(Quad {
            u: [from, to],
            z: [low, high],
            rise: 0.0,
            turned: false,
            along: [share(from), share(to)],
            up: [1.0, 0.0],
            art: Art::Label,
            tint: Tint::Ink,
            alpha,
            layer: layer::LABEL,
            tie: wall.tie(10, k, 0),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The demo's lot: x >= 192 m, y < 64 m of a 256 m region.
    fn lot(x: i32, y: i32) -> bool {
        x >= 48 && y < 16
    }

    fn flat(_: f32, _: f32) -> f32 {
        20.0
    }

    fn view(me: Vec3, height: f32) -> View<'static> {
        View {
            cell: &lot,
            per_edge: 64,
            ground: &flat,
            height,
            me,
            eye: me + Vec3::new(-3.0, 0.0, 0.5),
            time: Some(2.0),
            label: Some(3.0),
        }
    }

    fn count(pieces: &[Piece], art: Art) -> usize {
        pieces.iter().filter(|p| p.art == art).count()
    }

    /// The lowest and the highest point of a piece.
    fn heights(p: &Piece) -> (f32, f32) {
        let corners = [
            p.origin,
            p.origin + p.edges[0],
            p.origin + p.edges[1],
            p.origin + p.edges[0] + p.edges[1],
        ];
        corners
            .iter()
            .fold((f32::MAX, f32::MIN), |(low, high), c| (low.min(c.z), high.max(c.z)))
    }

    #[test]
    fn the_reason_follows_the_collision_and_the_pass_list() {
        assert_eq!(Reason::of(1, false), Reason::Banned);
        // a ban stays a ban on a parcel that sells passes
        assert_eq!(Reason::of(1, true), Reason::Banned);
        assert_eq!(Reason::of(2, false), Reason::Group);
        assert_eq!(Reason::of(2, true), Reason::Group);
        assert_eq!(Reason::of(3, false), Reason::List);
        // the pass look only when the agent is just missing from the list
        assert_eq!(Reason::of(3, true), Reason::Pass);
    }

    #[test]
    fn the_borders_near_the_agent_come_as_whole_stretches() {
        // 3 m west of the lot, half way up its side
        let found = runs(&view(Vec3::new(189.0, 30.0, 21.0), PARCEL_HEIGHT));
        assert_eq!(
            found,
            vec![Run {
                south: false,
                line: 48,
                from: 4,
                to: 11
            }]
        );
        // at its north-west corner: the west side up to the corner, and
        // the north side from it
        let found = runs(&view(Vec3::new(190.0, 66.0, 21.0), PARCEL_HEIGHT));
        assert_eq!(
            found,
            vec![
                Run {
                    south: true,
                    line: 16,
                    from: 48,
                    to: 51
                },
                Run {
                    south: false,
                    line: 48,
                    from: 13,
                    to: 16
                },
            ]
        );
        // far from any border
        assert!(runs(&view(Vec3::new(100.0, 100.0, 21.0), PARCEL_HEIGHT)).is_empty());
    }

    #[test]
    fn the_region_edge_closes_the_parcel() {
        // against the region's east edge, where the lot has no neighbour
        let found = runs(&view(Vec3::new(253.0, 30.0, 21.0), PARCEL_HEIGHT));
        assert!(found.contains(&Run {
            south: false,
            line: 64,
            from: 4,
            to: 11
        }));
    }

    #[test]
    fn a_wall_at_hand_shows_its_grid_its_ribbon_and_its_ground() {
        let me = Vec3::new(189.0, 30.0, 21.0);
        let all = pieces(&view(me, PARCEL_HEIGHT));
        assert_eq!(count(&all, Art::Bubble), 1);
        assert!(count(&all, Art::Line) > 20);
        assert!(count(&all, Art::Node) > 40);
        assert_eq!(count(&all, Art::Ring), 1);
        // the band and its two edges
        assert_eq!(count(&all, Art::Plateau), 3);
        assert!(count(&all, Art::Label) >= 1);
        assert!(count(&all, Art::Glow) >= 4);
        for p in &all {
            assert!(p.alpha > 0.0 && p.alpha <= 1.0, "{p:?}");
            // no picture is read past its edges, where it would repeat
            assert!(p.st.iter().all(|c| (-1e-4..=1.0001).contains(c)), "{p:?}");
            // the wall stands 0.1 m east of x = 192 m, a few mm nearer the
            // camera for the pieces drawn over the others
            assert!((192.05..=192.1001).contains(&p.origin.x), "{p:?}");
        }
        // the ribbon is at the avatar's waist
        let band = all
            .iter()
            .find(|p| p.art == Art::Plateau && p.tint == Tint::Main)
            .expect("the band");
        let (low, high) = heights(band);
        assert!(low < me.z && low > me.z - 0.1);
        assert!(high > me.z + RIBBON_TALL && high < me.z + RIBBON_TALL + 0.1);
        // the grid's lines stand on whole metres from the border's start
        let column = all
            .iter()
            .find(|p| p.art == Art::Line && p.tint == Tint::Main && p.edges[1].z > 1.0)
            .expect("a column");
        let middle = column.origin.y + 0.5 * column.edges[0].y - SHIFT;
        assert!((middle - middle.round()).abs() < 1e-3);
    }

    #[test]
    fn the_grid_and_the_ribbon_follow_the_avatar_in_the_sky() {
        let me = Vec3::new(189.0, 30.0, 3000.0);
        let all = pieces(&view(me, BAN_HEIGHT));
        assert_eq!(count(&all, Art::Bubble), 1);
        assert_eq!(count(&all, Art::Plateau), 3);
        // nothing of the ground from up there
        assert_eq!(count(&all, Art::Glow), 0);
        for p in &all {
            let (low, high) = heights(p);
            assert!(low > me.z - REACH - 1.0 && high < me.z + REACH + 1.0, "{p:?}");
        }
        // over a 50 m wall there is no wall
        assert!(pieces(&view(me, PARCEL_HEIGHT)).is_empty());
    }

    #[test]
    fn nothing_shows_over_the_top_of_the_wall() {
        // the ground is at 20 m: the wall ends at 70 m
        let me = Vec3::new(189.0, 30.0, 68.0);
        let all = pieces(&view(me, PARCEL_HEIGHT));
        assert!(count(&all, Art::Line) > 0);
        for p in &all {
            assert!(heights(p).1 <= 70.0 + 1e-3, "{p:?}");
        }
        // one metre higher the ribbon would pass the top: it goes
        let higher = pieces(&view(Vec3::new(189.0, 30.0, 69.8), PARCEL_HEIGHT));
        assert_eq!(count(&higher, Art::Plateau), 0);
        assert_eq!(count(&higher, Art::Label), 0);
        assert!(count(&higher, Art::Line) > 0);
    }

    #[test]
    fn further_away_only_the_ground_line_is_left_then_nothing() {
        // 10 m west of the wall
        let all = pieces(&view(Vec3::new(182.1, 30.0, 21.0), PARCEL_HEIGHT));
        assert!(count(&all, Art::Glow) > 0);
        assert!(all.iter().all(|p| matches!(p.art, Art::Glow | Art::Line)));
        assert!(all.iter().all(|p| p.tint != Tint::Main || p.art == Art::Glow));
        // 14 m west of it
        assert!(pieces(&view(Vec3::new(178.0, 30.0, 21.0), PARCEL_HEIGHT)).is_empty());
    }

    #[test]
    fn the_label_reads_from_the_camera_side() {
        let me = Vec3::new(189.0, 30.0, 21.0);
        let mut v = view(me, PARCEL_HEIGHT);
        v.time = None;
        // from the west, looking east, the border's y grows to the left
        let west = pieces(&v);
        let label = west.iter().find(|p| p.art == Art::Label).expect("a label");
        assert!(label.st[0] > label.st[2]);
        // the ribbon's top is the picture's
        assert_eq!((label.st[1], label.st[3]), (1.0, 0.0));
        v.eye = me + Vec3::new(6.0, 0.0, 0.5);
        let east = pieces(&v);
        let label = east.iter().find(|p| p.art == Art::Label).expect("a label");
        assert!(label.st[0] < label.st[2]);
        // and the pieces stand on the camera's side of the wall
        assert!(label.origin.x > 192.1);
        // no label before it is drawn
        v.label = None;
        assert_eq!(count(&pieces(&v), Art::Label), 0);
    }

    #[test]
    fn reduced_motion_keeps_the_wall_still() {
        let me = Vec3::new(189.0, 30.0, 21.0);
        let mut v = view(me, PARCEL_HEIGHT);
        v.time = None;
        let still = pieces(&v);
        assert_eq!(count(&still, Art::Ring), 0);
        assert_eq!(still, pieces(&v));
    }

    #[test]
    fn a_grid_line_and_its_picture_make_the_round_bubble() {
        // the bell of a distance is the product of the bells of its two
        // axes: a line's alpha times its picture is the bubble's
        for (x, z) in [(0.2f32, 0.5f32), (0.7, 0.1), (0.4, 0.4)] {
            let round = bell(x.hypot(z));
            assert!((bell(x) * bell(z) - round).abs() < 1e-6);
        }
        // and the bubble is gone at its edge
        assert!(LINE_ALPHA * bell(1.0) < 0.004);
    }

    #[test]
    fn the_pieces_of_a_wall_are_sorted_from_the_fill_to_the_label() {
        let me = Vec3::new(189.0, 30.0, 21.0);
        let v = view(me, PARCEL_HEIGHT);
        let all = pieces(&v);
        let far = |art: Art| {
            let p = all.iter().find(|p| p.art == art).expect("a piece");
            p.sort.distance(v.eye)
        };
        assert!(far(Art::Bubble) > far(Art::Node));
        assert!(far(Art::Node) > far(Art::Plateau));
        assert!(far(Art::Plateau) > far(Art::Label));
        // every piece has a number of its own
        let mut ties: Vec<u32> = all.iter().map(|p| p.tie).collect();
        ties.sort_unstable();
        ties.dedup();
        assert_eq!(ties.len(), all.len());
    }
}
