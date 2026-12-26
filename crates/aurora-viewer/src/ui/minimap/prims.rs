// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/llnetmap.cpp
//     Copyright (C) 2001-2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/llviewerobject.cpp, newview/llviewerobjectlist.cpp,
//   llprimitive/object_flags.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (prim height filter) and Cinder Roxley
//     (FS:CR, phantom prim opacity)
//   [Firestorm] newview/app_settings/settings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   [Second Life viewer] llmath/xform.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The prims of the mini-map, each as the ground it covers: its box turned
//! like the object (a disc or an oval for a cylinder or a sphere), lighter
//! as it stands taller and with the shadow of its height, the lowest first
//! so that a roof lies over its floor. What stands wholly above our head is
//! a ghost, as on a floor plan: the rooms under a roof or a sky platform
//! still read.
//!
//! Which prims are drawn, and their colour by owner and kind, follow
//! LLViewerObjectList::renderObjectsForMap (indra/newview/
//! llviewerobjectlist.cpp, originally LGPL 2.1; Alchemy's is the same but
//! for the names of its settings). Firestorm draws each as a square of the
//! prim's mean size, no larger than MiniMapPrimMaxRadius
//! (LLNetMap::renderScaledPointGlobal), into an image redone twice a second
//! from a walk of its list. Differences, of our own:
//! - the real outline at its real size, in softer shades of the same
//!   colours; a large one is see-through instead of cut to 32 m;
//! - what is larger on a side than a prim can be built with on our region
//!   (`scenery`) is left out: a megaprim of old, almost always scenery (a
//!   region surround, a sea, the shell of a skybox), whose see-through
//!   layers stacked into a grey sheet over the whole map (#6337). The
//!   reference viewers draw it as a square of MiniMapPrimMaxRadius at its
//!   centre (32 m across in Firestorm), which says nothing of where it lies;
//! - a prim that is ours or accented is at least five points wide at any
//!   zoom, where Firestorm gives it four metres;
//! - the ghosts above our head.
//!
//! Nothing is redone twice a second: the outlines are triangles kept in
//! the map's own points, north up, redone when a prim the map draws
//! arrives, leaves, moves, turns or changes its size or its kind
//! (`ObjectStore::mapped_revision`; an update of its text, colour or
//! textures redoes nothing), when the zoom does or when the frame leaves
//! what was outlined. They stay on the GPU from one frame to the next
//! (`aurora_render::ui_kept`): a frame hands over where they go, not the
//! triangles. Through egui they were copied twice a frame, 0.37 ms of each
//! for the 61 000 vertices of a busy region seen whole (a grid reading of
//! 2026-12-11).

use super::View;
use crate::settings::MapSettings;
use crate::world::World;
use crate::world::footprints::{Footprint, Ground, kept_axes};
use crate::world::objects::{MAP_MIN_SIZE, Object};
use aurora_prim::params::{
    LL_PCODE_PATH_CIRCLE, LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, LL_PCODE_PROFILE_MASK,
};
use aurora_render::ui_kept::{Kept, Place, Slot};
use egui::epaint::{Mesh, Vertex, WHITE_UV};
use egui::{Color32, Pos2, Rect, pos2};
use glam::{Quat, Vec2, Vec3};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

// Flags of the object update (llprimitive/object_flags.h).
const FLAGS_USE_PHYSICS: u32 = 1 << 0;
const FLAGS_OBJECT_YOU_OWNER: u32 = 1 << 5;
const FLAGS_SCRIPTED: u32 = 1 << 6;
const FLAGS_PHANTOM: u32 = 1 << 10;
const FLAGS_OBJECT_GROUP_OWNED: u32 = 1 << 18;
const FLAGS_TEMPORARY_ON_REZ: u32 = 1 << 29;

/// MiniMapPrimMaxVertDistance: prims further above or below us are left out.
const PRIM_MAX_VERT_DISTANCE: f32 = 256.0;
/// What a prim's side may pass the largest a prim can be built with before
/// it is scenery: the scale of an update is a float.
const SCENERY_SLACK: f32 = 0.01;
/// FSNetMapPhantomOpacity, as a share of the prim's own opacity.
const PHANTOM_OPACITY: f32 = 90.0 / 255.0;
/// A prim wholly above this height over our avatar is a ghost.
const HEAD_ROOM: f32 = 2.0;
/// Our height is read in steps of this size for the ghosts.
const CUT_STEP: f32 = 0.5;
/// While the zoom or our height changes, the outlines are redone at most
/// this often: between two, the last ones are scaled with the map.
const REFRESH: Duration = Duration::from_millis(100);
/// How the outlines reach the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    /// From the renderer's buffers, which keep them.
    Kept,
    /// As a shape of the frame: the triangles in view, copied at every frame.
    Shapes,
    Alternate,
}

/// AURORA_MAP_PRIMS=shapes hands the triangles to egui at every frame, as
/// before; `alt` alternates the two ways by the second (one second in three
/// as shapes), for a reading of both at the same place.
fn way_of(word: Option<&str>) -> Way {
    match word {
        Some("shapes") => Way::Shapes,
        Some("alt") => Way::Alternate,
        _ => Way::Kept,
    }
}

fn way() -> Way {
    static WAY: std::sync::OnceLock<Way> = std::sync::OnceLock::new();
    *WAY.get_or_init(|| way_of(std::env::var("AURORA_MAP_PRIMS").ok().as_deref()))
}

static SHAPES_NOW: AtomicBool = AtomicBool::new(false);

/// `AURORA_MAP_PRIMS=alt`: the way of second `n` (true: as shapes), the
/// same seconds as `AURORA_IMPOSTOR_POSES=alt`. None without `alt`.
pub fn alternate(n: u64) -> Option<bool> {
    (way() == Way::Alternate).then(|| {
        let old = n.is_multiple_of(3);
        SHAPES_NOW.store(old, Ordering::Relaxed);
        old
    })
}

fn as_shapes() -> bool {
    match way() {
        Way::Kept => false,
        Way::Shapes => true,
        Way::Alternate => SHAPES_NOW.load(Ordering::Relaxed),
    }
}

/// Prims that move are outlined again at most this often (twice a second
/// in LLNetMap::draw).
const MOVES: Duration = Duration::from_millis(250);
/// The outlines are kept while the zoom stays within this of theirs.
const ZOOM_KEPT: std::ops::RangeInclusive<f32> = 0.9..=1.1;
/// Metres outlined past twice the frame, so that a walk redoes them rarely.
const MARGIN: f32 = 24.0;
/// The outlines are redone when the frame is this many metres short of
/// leaving them: they are made away from the frame, and come a frame or two
/// later.
const EARLY: f32 = 8.0;
/// A mesh one of whose own axes stands within 20 degrees of the world's up
/// (this cosine) is drawn as its footprint seen along that axis; one that
/// leans more keeps its box.
const UPRIGHT: f32 = 0.94;

// Sizes on the map, in points.
/// Half the least width drawn: a wall seen from above keeps a line.
const MIN_HALF: f32 = 0.75;
/// The least reach of a prim that is ours or accented.
const MIN_REACH: f32 = 2.5;
/// A side shorter than this does not show.
const SLIVER: f32 = 0.2;
/// A prim that would not reach this far from its centre is left out.
const DOT: f32 = 0.5;
/// Under this reach a prim casts no shadow.
const SPECK: f32 = 2.0;
/// From this half-width a prim has its darker rim.
const BODY: f32 = 2.5;
/// How far the rim fades into the fill.
const RIM: f32 = 1.25;
/// A mesh that reaches less far than this keeps its box: its footprint
/// would not show.
const SHAPED: f32 = 5.0;
/// From this width a mesh has all the corners of its footprint.
const DETAILED: f32 = 32.0;
/// The shadow falls to the south-east, this long per metre of height.
const SHADOW_TOWARDS: Vec2 = Vec2::new(0.6, 0.8);
const SHADOW_SLOPE: f32 = 0.3;
const SHADOW_SPAN: Range<f32> = 0.75..3.2;
const SHADOW: Color32 = Color32::from_black_alpha(77);

/// The shades of a kind of prim: its fill when it stands tall and when it
/// lies flat, its rim, and how much of the rim shows over the fill.
struct Tone {
    high: [u8; 3],
    low: [u8; 3],
    edge: [u8; 3],
    rim: f32,
}

// NetMapOtherOwnAboveWater, NetMapYouOwnAboveWater, NetMapGroupOwnAboveWater,
// NetMapScripted and NetMapTempOnRez, NetMapYouPhysical, NetMapOtherPhysical
// and NetMapGroupPhysical: grey, cyan, magenta, orange, red and green.
static OTHERS: Tone = Tone {
    high: [238, 241, 230],
    low: [170, 179, 154],
    edge: [27, 30, 38],
    rim: 0.55,
};
static YOURS: Tone = Tone {
    high: [103, 232, 249],
    low: [34, 211, 238],
    edge: [14, 116, 144],
    rim: 0.9,
};
static GROUPS: Tone = Tone {
    high: [240, 171, 252],
    low: [232, 121, 249],
    edge: [162, 28, 175],
    rim: 0.9,
};
static ACCENTED: Tone = Tone {
    high: [253, 186, 116],
    low: [251, 146, 60],
    edge: [194, 65, 12],
    rim: 0.9,
};
static YOUR_PHYSICAL: Tone = Tone {
    high: [252, 165, 165],
    low: [248, 113, 113],
    edge: [185, 28, 28],
    rim: 0.9,
};
static OTHER_PHYSICAL: Tone = Tone {
    high: [134, 239, 172],
    low: [74, 222, 128],
    edge: [21, 128, 61],
    rim: 0.9,
};
/// What a prim under the water takes of its colour (the BelowWater colours).
const DEEP: [u8; 3] = [38, 64, 92];
/// A ghost's fill and rim, of its own colour.
const GHOST_FILL: f32 = 0.14;
const GHOST_RIM: f32 = 0.55;
/// Our feet, under the height of our avatar.
const FEET: f32 = 1.0;
/// A prim whose top lies this far under our feet steps back, wholly at the
/// end of the span: the level we stand on reads first.
const DEPTH: Range<f32> = 8.0..48.0;
/// What it then takes of its colour, and what it keeps of its opacity.
const FAR: [u8; 3] = [58, 64, 78];
const FAR_TINT: f32 = 0.3;
const FAR_OPACITY: f32 = 0.5;

/// The kinds the map's options accent, as renderObjectsForMap reads them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Accents {
    physical: bool,
    scripted: bool,
    temporary: bool,
}

impl Accents {
    fn of(opts: &MapSettings) -> Accents {
        Accents {
            physical: opts.mini_physical,
            scripted: opts.mini_scripted,
            temporary: opts.mini_temp_on_rez,
        }
    }

    fn any(self, flags: u32) -> bool {
        (self.physical && flags & FLAGS_USE_PHYSICS != 0)
            || (self.scripted && flags & FLAGS_SCRIPTED != 0)
            || (self.temporary && flags & FLAGS_TEMPORARY_ON_REZ != 0)
    }
}

/// renderObjectsForMap's colour: by owner, then the accented kinds, the
/// last one winning.
fn tone_of(flags: u32, accents: Accents) -> &'static Tone {
    let you = flags & FLAGS_OBJECT_YOU_OWNER != 0;
    let mut tone = match (you, flags & FLAGS_OBJECT_GROUP_OWNED != 0) {
        (false, _) => &OTHERS,
        (true, false) => &YOURS,
        (true, true) => &GROUPS,
    };
    if accents.scripted && flags & FLAGS_SCRIPTED != 0 {
        tone = &ACCENTED;
    }
    if accents.physical && flags & FLAGS_USE_PHYSICS != 0 {
        tone = if you { &YOUR_PHYSICAL } else { &OTHER_PHYSICAL };
    }
    if accents.temporary && flags & FLAGS_TEMPORARY_ON_REZ != 0 {
        tone = &ACCENTED;
    }
    tone
}

fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    std::array::from_fn(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8)
}

fn tint(c: [u8; 3], opacity: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], (opacity.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// How a prim is painted: its fill, its rim, and the length of its shadow
/// in points (none at zero).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    fill: Color32,
    edge: Color32,
    shadow: f32,
}

/// What `look` reads of a prim.
#[derive(Clone, Copy)]
struct Seen {
    flags: u32,
    /// Under its region's water.
    sunk: bool,
    /// Wholly above our head.
    ghost: bool,
    /// How far its top lies under our feet, in metres (0 at our level).
    deep: f32,
    /// Its height, and the side of the square covering as much ground.
    height: f32,
    side: f32,
}

fn look(seen: Seen, accents: Accents, ppm: f32) -> Look {
    let tone = tone_of(seen.flags, accents);
    // a wall is lighter than a floor
    let lift = ((seen.height - 0.4) / 2.1).clamp(0.0, 1.0);
    let lift = lift * lift * (3.0 - 2.0 * lift);
    let mut body = mix(tone.low, tone.high, lift);
    let mut edge = mix(body, tone.edge, tone.rim);
    if seen.sunk {
        (body, edge) = (mix(body, DEEP, 0.45), mix(edge, DEEP, 0.3));
    }
    if seen.ghost {
        return Look {
            fill: tint(body, GHOST_FILL),
            edge: tint(body, GHOST_RIM),
            shadow: 0.0,
        };
    }
    // far under our feet it steps back, as the ground does from a tower
    let far = ((seen.deep - DEPTH.start) / (DEPTH.end - DEPTH.start)).clamp(0.0, 1.0);
    let far = far * far * (3.0 - 2.0 * far);
    (body, edge) = (mix(body, FAR, FAR_TINT * far), mix(edge, FAR, FAR_TINT * far));
    // the larger, the more of the map shows through: what the cap of
    // MiniMapPrimMaxRadius is for
    let mut opacity = (1.4 - seen.side / 48.0).clamp(0.35, 1.0) * (1.0 - (1.0 - FAR_OPACITY) * far);
    let phantom = seen.flags & FLAGS_PHANTOM != 0;
    if phantom {
        opacity *= PHANTOM_OPACITY;
    }
    let shadow = (seen.height * SHADOW_SLOPE * ppm).min(SHADOW_SPAN.end) * (1.0 - far);
    Look {
        fill: tint(body, opacity),
        edge: tint(edge, opacity.max(0.7 * (1.0 - (1.0 - FAR_OPACITY) * far))),
        shadow: if phantom || shadow < SHADOW_SPAN.start { 0.0 } else { shadow },
    }
}

/// What a prim's shape leaves on the ground.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Outline {
    /// Its box: a box, a prism, a torus, a sculpted prim, a mesh.
    Block,
    /// A cylinder or a cone: a disc along its axis.
    Drum,
    /// A sphere.
    Ball,
}

fn outline_of(o: &Object) -> Outline {
    if o.extra.sculpt.is_some() || o.volume.sculpt.is_some() {
        return Outline::Block;
    }
    match (o.volume.profile.curve_type & LL_PCODE_PROFILE_MASK, o.volume.path.curve_type) {
        (LL_PCODE_PROFILE_CIRCLE, LL_PCODE_PATH_LINE) => Outline::Drum,
        (LL_PCODE_PROFILE_CIRCLE_HALF, LL_PCODE_PATH_CIRCLE) => Outline::Ball,
        _ => Outline::Block,
    }
}

/// The asset of a prim that is a mesh.
fn mesh_of(o: &Object) -> Option<uuid::Uuid> {
    let volume = o.visual_volume();
    volume.sculpt.filter(|_| volume.is_mesh()).map(|sculpt| sculpt.texture)
}

/// A prim seen from above: its three half-axes on the ground, in metres (x
/// east, y north), and half its height.
#[derive(Clone, Copy, Debug)]
struct Shape {
    kind: Outline,
    axes: [Vec2; 3],
    half_height: f32,
}

impl Shape {
    fn of(kind: Outline, scale: Vec3, rotation: Quat) -> Shape {
        let half = scale * 0.5;
        let x = rotation * Vec3::new(half.x, 0.0, 0.0);
        let y = rotation * Vec3::new(0.0, half.y, 0.0);
        let z = rotation * Vec3::new(0.0, 0.0, half.z);
        let half_height = match kind {
            Outline::Block => x.z.abs() + y.z.abs() + z.z.abs(),
            Outline::Drum => x.z.hypot(y.z) + z.z.abs(),
            Outline::Ball => Vec3::new(x.z, y.z, z.z).length(),
        };
        Shape {
            kind,
            axes: [x.truncate(), y.truncate(), z.truncate()],
            half_height,
        }
    }

    /// The side of the square that covers as much ground as its box.
    fn side(&self) -> f32 {
        let [a, b, c] = self.axes;
        (4.0 * (a.perp_dot(b).abs() + a.perp_dot(c).abs() + b.perp_dot(c).abs())).sqrt()
    }

    /// Its outline around its centre in points (x east, y south) at `ppm`
    /// points per metre, reaching `min_reach` at least.
    fn outline(&self, ppm: f32, min_reach: f32) -> Poly {
        let [a, b, c] = self.axes.map(|v| Vec2::new(v.x, -v.y) * ppm);
        let mut poly = match self.kind {
            Outline::Block => zonogon(&[a, b, c]),
            Outline::Drum => {
                let (long, short) = oval(&[a, b]);
                swept(long, short, c)
            }
            Outline::Ball => {
                let (long, short) = oval(&[a, b, c]);
                swept(long, short, Vec2::ZERO)
            }
        };
        let reach = poly.reach();
        if reach < min_reach && reach > 0.0 {
            for p in &mut poly.points[..poly.len] {
                *p *= min_reach / reach;
            }
        }
        poly
    }
}

/// The most corners an outline has: an oval of 40 sides and the two more
/// of its sweep.
const MAX_POINTS: usize = 42;

/// A convex outline around the origin.
#[derive(Clone, Copy)]
struct Poly {
    points: [Vec2; MAX_POINTS],
    len: usize,
}

impl Poly {
    fn new() -> Poly {
        Poly {
            points: [Vec2::ZERO; MAX_POINTS],
            len: 0,
        }
    }

    fn push(&mut self, p: Vec2) {
        if self.len < MAX_POINTS {
            self.points[self.len] = p;
            self.len += 1;
        }
    }

    fn points(&self) -> &[Vec2] {
        &self.points[..self.len]
    }

    fn reach(&self) -> f32 {
        self.points().iter().map(|p| p.length_squared()).fold(0.0, f32::max).sqrt()
    }
}

/// The outline of a box seen from above: every sum of its three half-axes
/// taken forwards or backwards, a hexagon at most. A side too short to show
/// is left out, and a box seen as a line keeps a width that shows.
fn zonogon(sides: &[Vec2]) -> Poly {
    let mut kept = [Vec2::ZERO; 3];
    let mut n = 0;
    for &s in sides.iter().take(3) {
        if s.length_squared() > SLIVER * SLIVER {
            kept[n] = s;
            n += 1;
        }
    }
    kept[..n].sort_unstable_by(|a, b| b.length_squared().total_cmp(&a.length_squared()));
    let along = if n == 0 { Vec2::X } else { kept[0].normalize() };
    let width: f32 = kept[..n].iter().skip(1).map(|s| along.perp_dot(*s).abs()).sum();
    if width < MIN_HALF {
        // seen as a line: all its length, and a width that shows
        let length: f32 = kept[..n].iter().map(|s| along.dot(*s).abs()).sum();
        kept[0] = along * length.max(MIN_HALF);
        kept[1] = along.perp() * MIN_HALF;
        n = 2;
    }
    // every side turned to the same half of the plane, then in the order
    // of their angles: the outline follows them once forwards, once back
    for s in &mut kept[..n] {
        if s.y < 0.0 || (s.y == 0.0 && s.x < 0.0) {
            *s = -*s;
        }
    }
    kept[..n].sort_unstable_by(|a, b| {
        let turn = a.perp_dot(*b);
        if turn > 0.0 {
            std::cmp::Ordering::Less
        } else if turn < 0.0 {
            std::cmp::Ordering::Greater
        } else {
            std::cmp::Ordering::Equal
        }
    });
    let mut poly = Poly::new();
    let mut p = -kept[..n].iter().copied().sum::<Vec2>();
    poly.push(p);
    for s in &kept[..n] {
        p += *s * 2.0;
        poly.push(p);
    }
    for s in &kept[..n - 1] {
        p -= *s * 2.0;
        poly.push(p);
    }
    poly
}

/// The long and the short half-axis of the oval that a disc or a ball
/// leaves on the ground, from its half-axes seen from above.
fn oval(spokes: &[Vec2]) -> (Vec2, Vec2) {
    let (mut xx, mut xy, mut yy) = (0.0f32, 0.0f32, 0.0f32);
    for s in spokes {
        xx += s.x * s.x;
        xy += s.x * s.y;
        yy += s.y * s.y;
    }
    let mean = (xx + yy) * 0.5;
    let spread = ((xx - yy) * 0.5).hypot(xy);
    let along = if spread <= mean * 1e-6 {
        Vec2::X
    } else {
        let (p, q) = (Vec2::new(xy, mean + spread - xx), Vec2::new(mean + spread - yy, xy));
        (if p.length_squared() > q.length_squared() { p } else { q }).normalize()
    };
    (along * (mean + spread).sqrt(), along.perp() * (mean - spread).max(0.0).sqrt())
}

/// The oval of half-axes `long` and `short`, drawn out along `sweep` on
/// both sides: a cylinder lying down is a bar with round ends.
fn swept(long: Vec2, short: Vec2, sweep: Vec2) -> Poly {
    if short.length_squared() <= SLIVER * SLIVER {
        // a disc seen on its edge
        return zonogon(&[long, sweep]);
    }
    let (long, short) = (long.clamp_length_min(MIN_HALF), short.clamp_length_min(MIN_HALF));
    let sides = ((long.length().sqrt() * 5.5).ceil() as usize).clamp(8, 40) & !1;
    let drawn_out = sweep.length_squared() > SLIVER * SLIVER;
    let (ll, ss) = (long.length_squared(), short.length_squared());
    let turn = |k: f32| (std::f32::consts::TAU * k / sides as f32).sin_cos();
    // which end of the sweep a side of the rim belongs to: the one its way
    // out points to (the way out of the side from corner k - ½ to k + ½ is
    // the oval's own at k)
    let end = |k: f32| {
        let (sin, cos) = turn(k);
        let out = long * (cos / ll) + short * (sin / ss);
        if out.dot(sweep) >= 0.0 { 1.0 } else { -1.0 }
    };
    let mut poly = Poly::new();
    for k in 0..sides {
        let (sin, cos) = turn(k as f32);
        let p = long * cos + short * sin;
        if !drawn_out {
            poly.push(p);
            continue;
        }
        // a corner between two sides of the same end goes there; the two
        // where the ends meet are at both, a straight side between them
        let (before, after) = (end(k as f32 - 0.5), end(k as f32 + 0.5));
        poly.push(p + sweep * before);
        if after != before {
            poly.push(p + sweep * after);
        }
    }
    poly
}

/// Where each corner goes when the outline grows by one point (along the
/// normals of its two sides), and the least distance from the centre to a
/// side. `outwards`: the sign of the way out of a side `d` along
/// `(d.y, -d.x)`; a convex outline tells it by the way it turns (None).
fn miters(points: &[Vec2], outwards: Option<f32>, out: &mut [Vec2; MAX_POINTS]) -> f32 {
    let n = points.len();
    let outwards = outwards.unwrap_or_else(|| {
        let twice_area: f32 = (0..n).map(|i| points[i].perp_dot(points[(i + 1) % n])).sum();
        if twice_area >= 0.0 { 1.0 } else { -1.0 }
    });
    let normal = |i: usize| {
        let d = points[(i + 1) % n] - points[i];
        Vec2::new(d.y, -d.x).normalize_or_zero() * outwards
    };
    let mut inside = f32::MAX;
    let mut before = normal(n - 1);
    for i in 0..n {
        let after = normal(i);
        if after != Vec2::ZERO {
            inside = inside.min(after.dot(points[i]));
        }
        out[i] = (before + after) / (1.0 + before.dot(after)).max(0.25);
        before = after;
    }
    inside.max(0.0)
}

/// One prim among the triangles: where it is and how far it reaches, in
/// the map's points, and which vertices and indices are its own.
struct Mark {
    center: Vec2,
    radius: f32,
    vertices: Range<usize>,
    indices: Range<usize>,
}

/// The triangles of the outlines, one mesh for all the prims.
#[derive(Default)]
struct Canvas {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
}

impl Canvas {
    fn point(&mut self, at: Vec2, color: Color32) {
        self.vertices.push(Vertex {
            pos: pos2(at.x, at.y),
            uv: WHITE_UV,
            color,
        });
    }

    /// A ring of corners per entry of `rings` (how far it grows the
    /// outline, and its colour), the outermost first, and the bands between
    /// them. The first corner of the last ring.
    fn bands(&mut self, at: Vec2, points: &[Vec2], miters: &[Vec2], rings: &[(f32, Color32)]) -> u32 {
        let n = points.len() as u32;
        let start = self.vertices.len() as u32;
        for (r, &(grow, color)) in rings.iter().enumerate() {
            for (p, m) in points.iter().zip(miters) {
                self.point(at + *p + *m * grow, color);
            }
            if r > 0 {
                let (outer, inner) = (start + (r as u32 - 1) * n, start + r as u32 * n);
                for i in 0..n {
                    let j = (i + 1) % n;
                    self.indices
                        .extend([outer + i, outer + j, inner + j, outer + i, inner + j, inner + i]);
                }
            }
        }
        start + (rings.len() as u32).saturating_sub(1) * n
    }

    /// An outline filled: its `bands`, the last ring closed on its centre.
    fn fill(&mut self, at: Vec2, points: &[Vec2], miters: &[Vec2], rings: &[(f32, Color32)]) {
        let n = points.len() as u32;
        let last = self.bands(at, points, miters, rings);
        let Some(&(_, color)) = rings.last() else {
            return;
        };
        let centre = last + n;
        self.point(at, color);
        for i in 0..n {
            self.indices.extend([centre, last + i, last + (i + 1) % n]);
        }
    }

    /// A prim: its fill with soft sides, so that it stays smooth turned any
    /// way, its rim too when it has the room; its shadow first, which a
    /// tiny one leaves out.
    fn mark(&mut self, at: Vec2, poly: &Poly, look: &Look, feather: f32) -> Mark {
        let (first, first_index) = (self.vertices.len(), self.indices.len());
        let points = poly.points();
        let mut grown = [Vec2::ZERO; MAX_POINTS];
        let inside = miters(points, None, &mut grown);
        let grown = &grown[..points.len()];
        let reach = poly.reach();
        let (clear, half) = (Color32::TRANSPARENT, feather * 0.5);
        // how far the soft side goes into a narrow one
        let soft = half.min(inside * 0.5);
        if look.shadow > 0.0 && reach >= SPECK {
            let cast = at + SHADOW_TOWARDS * look.shadow;
            self.fill(cast, points, grown, &[(half, clear), (-soft, SHADOW)]);
        }
        if inside < BODY {
            self.fill(at, points, grown, &[(half, clear), (-soft, look.fill)]);
        } else {
            self.fill(at, points, grown, &[(half, clear), (-half, look.edge), (-half - RIM, look.fill)]);
        }
        Mark {
            center: at,
            radius: reach + feather + look.shadow,
            vertices: first..self.vertices.len(),
            indices: first_index..self.indices.len(),
        }
    }

    /// What a footprint covers, its points already the map's, around `at`:
    /// its triangles in `fill`, and along each of its loops a soft side in
    /// `side`, `grow` points out of it.
    #[allow(clippy::too_many_arguments)]
    fn cover(&mut self, at: Vec2, placed: &[Vec2], ground: &Ground, outwards: f32, grow: f32, feather: f32, fill: Color32, side: Color32) {
        let start = self.vertices.len() as u32;
        for p in &placed[..ground.filled()] {
            self.point(at + *p, fill);
        }
        self.indices.extend(ground.triangles.iter().map(|i| start + *i as u32));
        let clear = Color32::TRANSPARENT;
        let mut miter = [Vec2::ZERO; MAX_POINTS];
        for l in &ground.loops {
            let points = &placed[l.clone()];
            if points.len() > MAX_POINTS {
                continue;
            }
            miters(points, Some(outwards), &mut miter);
            let miter = &miter[..points.len()];
            if grow > 0.0 {
                self.bands(at, points, miter, &[(grow + feather, clear), (grow, side), (0.0, side)]);
            } else {
                self.bands(at, points, miter, &[(feather, clear), (0.0, side)]);
            }
        }
    }

    /// A mesh: what its footprint covers, a point `p` of it at
    /// `at + axes.0 * p.x + axes.1 * p.y`, painted like a prim: its shadow,
    /// its fill with soft sides, and its rim when it has the room. Narrower
    /// than a line that shows (a fence), it is grown to one.
    fn ground(&mut self, at: Vec2, axes: (Vec2, Vec2), ground: &Ground, look: &Look, feather: f32) -> Mark {
        let (first, first_index) = (self.vertices.len(), self.indices.len());
        let placed: Vec<Vec2> = ground.points.iter().map(|p| axes.0 * p.x + axes.1 * p.y).collect();
        // what is covered lies on the left of a loop in the mesh's own
        // axes: the way out of it here
        let outwards = if axes.0.perp_dot(axes.1) >= 0.0 { 1.0 } else { -1.0 };
        let covered: f32 = ground
            .triangles
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| placed[i as usize]);
                (b - a).perp_dot(c - a).abs() * 0.5
            })
            .sum();
        let around: f32 = ground
            .loops
            .iter()
            .map(|l| {
                let l = &placed[l.clone()];
                (0..l.len()).map(|i| l[i].distance(l[(i + 1) % l.len()])).sum::<f32>()
            })
            .sum();
        // half its width, were it one long strip
        let inside = if around > 0.0 { covered / around } else { 0.0 };
        let reach = placed.iter().map(|p| p.length_squared()).fold(0.0, f32::max).sqrt();
        let grow = (MIN_HALF - inside).max(0.0);
        if look.shadow > 0.0 && reach >= SPECK {
            let cast = at + SHADOW_TOWARDS * look.shadow;
            self.cover(cast, &placed, ground, outwards, grow, feather, SHADOW, SHADOW);
        }
        if inside < BODY {
            self.cover(at, &placed, ground, outwards, grow, feather, look.fill, look.fill);
        } else {
            self.cover(at, &placed, ground, outwards, 0.0, feather, look.fill, look.edge);
            // the rim lies over the fill and fades into it: what brings
            // the fill to the rim's own opacity
            let [r, g, b, edge] = look.edge.to_srgba_unmultiplied();
            let (edge, fill) = (edge as f32 / 255.0, look.fill.a() as f32 / 255.0);
            let over = if fill < 1.0 {
                ((edge - fill) / (1.0 - fill)).clamp(0.0, 1.0)
            } else {
                edge
            };
            let rim = Color32::from_rgba_unmultiplied(r, g, b, (over * 255.0).round() as u8);
            let mut miter = [Vec2::ZERO; MAX_POINTS];
            for l in &ground.loops {
                let points = &placed[l.clone()];
                if points.len() > MAX_POINTS {
                    continue;
                }
                miters(points, Some(outwards), &mut miter);
                self.bands(at, points, &miter[..points.len()], &[(0.0, rim), (-RIM, Color32::TRANSPARENT)]);
            }
        }
        Mark {
            center: at,
            radius: reach + grow + feather + look.shadow,
            vertices: first..self.vertices.len(),
            indices: first_index..self.indices.len(),
        }
    }
}

/// What the outlines depend on besides the prims and the zoom.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Key {
    /// The origin of the main region: the positions are relative to it.
    anchor: (u32, u32),
    accents: Accents,
    /// Our height, in steps of `CUT_STEP`.
    cut: i32,
    /// The water heights of the regions.
    water: u64,
    feather: u32,
    /// What the prims keep of their opacity (0 to 255): the minimap's
    /// see-through slider (`MapSettings::mini_marks_see_through`).
    kept: u8,
    /// The largest side a prim can be built with on our region, past which
    /// a prim is scenery (`scenery`).
    largest: u32,
}

impl Key {
    fn of(world: &World, opts: &MapSettings, anchor: (u32, u32), feather: f32, see_through: f32) -> Key {
        let mut water = 0u64;
        for (handle, region) in &world.regions {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            handle.hash(&mut h);
            region.info.as_ref().map_or(20.0, |i| i.water_height).to_bits().hash(&mut h);
            water ^= h.finish();
        }
        Key {
            anchor,
            accents: Accents::of(opts),
            cut: (world.agent.position.z / CUT_STEP).round() as i32,
            water,
            feather: feather.to_bits(),
            kept: kept_of(see_through),
            largest: world.prim_limits().max.to_bits(),
        }
    }
}

/// What the prims keep of their opacity for the share of them that is to
/// be see-through (0 solid, 1 gone), from 0 to 255.
fn kept_of(see_through: f32) -> u8 {
    ((1.0 - see_through.clamp(0.0, 1.0)) * 255.0).round() as u8
}

/// The colours of `vertices` with `kept` of their opacity (premultiplied:
/// all four channels).
fn fade(vertices: &mut [egui::epaint::Vertex], kept: u8) {
    if kept == u8::MAX {
        return;
    }
    let k = u16::from(kept);
    let scale = |c: u8| ((u16::from(c) * k + 127) / 255) as u8;
    for v in vertices {
        let [r, g, b, a] = v.color.to_array();
        v.color = Color32::from_rgba_premultiplied(scale(r), scale(g), scale(b), scale(a));
    }
}

/// Our height in steps of `CUT_STEP`: the step the last outlines were made
/// for while it wavers around the edge of that step (an avatar that hovers,
/// or stands right between two), so that they are not redone for nothing.
fn cut_of(z: f32, last: Option<i32>) -> i32 {
    match last {
        Some(last) if (z - last as f32 * CUT_STEP).abs() < CUT_STEP * 0.75 => last,
        _ => (z / CUT_STEP).round() as i32,
    }
}

/// The outlines of the prims around a place, in the map's points: x east
/// and y south of the anchor, at `ppm` points per metre.
struct Outlines {
    key: Key,
    revision: Revision,
    at: Instant,
    /// How long they took to make.
    took: Duration,
    ppm: f32,
    /// What is outlined: the prims within `reach` metres of `around`
    /// (metres east and north of the anchor).
    around: Vec2,
    reach: f32,
    /// The lowest first.
    marks: Vec<Mark>,
    /// Their triangles, kept on the GPU while these outlines are drawn.
    kept: Kept,
}

/// What the outlines are made from, besides the key and the zoom.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Revision {
    /// `ObjectStore::mapped_revision`.
    prims: (u64, u64),
    /// `Footprints::revision`.
    shapes: u64,
}

impl Revision {
    fn of(world: &World) -> Revision {
        Revision {
            prims: world.objects.mapped_revision(),
            shapes: world.footprints.revision(),
        }
    }
}

/// A prim as its outline needs it, copied from the world.
#[derive(Clone)]
struct Sketch {
    /// Its centre: metres east and north of the anchor, and its height.
    at: Vec3,
    scale: Vec3,
    rotation: Quat,
    kind: Outline,
    flags: u32,
    /// Ours or of an accented kind: it shows at any zoom.
    singled: bool,
    /// The height of the water of its region.
    water: f32,
    /// A mesh that stands on one of its own axes: its footprint seen along
    /// that axis, once it is made.
    ground: Option<(Arc<Footprint>, usize)>,
}

/// Whether a prim of `scale` is scenery the map leaves out: larger on a
/// side than a prim can be built with on our region (`largest`: 64 m on
/// Second Life, DEFAULT_MAX_PRIM_SCALE of indra/llmath/xform.h; an OpenSim
/// region's own MaxPrimScale). Only a megaprim of old passes it.
fn scenery(scale: Vec3, largest: f32) -> bool {
    scale.max_element() > largest + SCENERY_SLACK
}

/// The prims a map draws within `reach` metres of `around` (metres east
/// and north of the anchor) at `ppm` points per metre: those of
/// renderObjectsForMap, and the parts of someone's large object
/// (`ObjectStore::map_part`), but for scenery (`scenery`, under the
/// key's `largest`). One too small to show at this zoom is left out,
/// unless it is ours or accented.
fn sketches(world: &World, key: Key, around: Vec2, reach: f32, ppm: f32) -> Vec<Sketch> {
    let (accents, largest) = (key.accents, f32::from_bits(key.largest));
    let agent_z = world.agent.position.z;
    let water: Vec<_> = world
        .regions
        .iter()
        .map(|(h, r)| (*h, r.info.as_ref().map_or(20.0, |i| i.water_height)))
        .collect();
    let mut sketches = Vec::new();
    for (_, o) in world.objects.mapped() {
        // ours too: a surround of our own covers our map as well
        if scenery(o.scale, largest) {
            continue;
        }
        let flags = o.update_flags;
        let singled = flags & FLAGS_OBJECT_YOU_OWNER != 0 || accents.any(flags);
        // no further than this from its centre
        let radius = o.scale.length() * 0.5;
        // LLViewerObject::setScale: ours, the large ones, the accented kinds
        if !(singled || radius * 2.0 > MAP_MIN_SIZE || world.objects.map_part(o)) {
            continue;
        }
        if !singled && radius * ppm < DOT {
            continue;
        }
        // a child follows its root; what an avatar wears is left out
        let (mut position, mut rotation) = (o.position, o.rotation);
        if o.parent_id != 0 {
            let Some(root) = world.objects.parent_of(o).and_then(|i| world.objects.get(i)) else {
                continue;
            };
            if root.is_avatar() || root.parent_id != 0 {
                continue;
            }
            (position, rotation) = (root.position + root.rotation * o.position, root.rotation * o.rotation);
        }
        if (position.z - agent_z).abs() > PRIM_MAX_VERT_DISTANCE {
            continue;
        }
        let Some(offset) = world.region_offset(o.key.region) else {
            continue;
        };
        let at = offset + position;
        if at.truncate().distance(around) - radius > reach {
            continue;
        }
        // a mesh large enough to show its shape
        let ground = mesh_of(o).filter(|_| radius * ppm >= SHAPED).and_then(|mesh| {
            let up = (rotation.inverse() * Vec3::Z).abs();
            let axis = (0..3).max_by(|a, b| up[*a].total_cmp(&up[*b]))?;
            let footprint = (up[axis] >= UPRIGHT).then(|| world.footprints.get(mesh, axis))?;
            Some((footprint?, axis))
        });
        sketches.push(Sketch {
            at,
            scale: o.scale,
            rotation,
            kind: outline_of(o),
            flags,
            singled,
            water: water.iter().find(|(h, _)| *h == o.key.region).map_or(20.0, |w| w.1),
            ground,
        });
    }
    sketches
}

/// A prim to outline.
struct Item {
    /// Metres east and north of the anchor, and its top.
    at: Vec2,
    top: f32,
    shape: Shape,
    look: Look,
    min_reach: f32,
    /// A mesh: its footprint, and the two axes it is drawn in, in the
    /// map's points.
    ground: Option<(Arc<Footprint>, (Vec2, Vec2))>,
}

impl Outlines {
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    fn of(world: &World, key: Key, revision: Revision, around: Vec2, reach: f32, ppm: f32, feather: f32, now: Instant) -> Outlines {
        let sketches = sketches(world, key, around, reach, ppm);
        Outlines::made(&sketches, key, revision, around, reach, ppm, feather, now)
    }

    /// The outlines of `sketches`: what takes time, and needs nothing of
    /// the world.
    #[allow(clippy::too_many_arguments)]
    fn made(sketches: &[Sketch], key: Key, revision: Revision, around: Vec2, reach: f32, ppm: f32, feather: f32, now: Instant) -> Outlines {
        let started = Instant::now();
        let level = key.cut as f32 * CUT_STEP;
        let mut items: Vec<Item> = sketches
            .iter()
            .map(|s| {
                let shape = Shape::of(s.kind, s.scale, s.rotation);
                let top = s.at.z + shape.half_height;
                let seen = Seen {
                    flags: s.flags,
                    sunk: s.at.z < s.water,
                    ghost: s.at.z - shape.half_height > level + HEAD_ROOM,
                    deep: (level - FEET - top).max(0.0),
                    height: shape.half_height * 2.0,
                    side: shape.side(),
                };
                let ground = s.ground.as_ref().map(|(footprint, axis)| {
                    let (a, b) = kept_axes(*axis);
                    // an axis of the mesh on the map: east and south
                    let on_map = |i: usize| {
                        let mut along = Vec3::ZERO;
                        along[i] = s.scale[i];
                        let along = s.rotation * along;
                        Vec2::new(along.x, -along.y) * ppm
                    };
                    (footprint.clone(), (on_map(a), on_map(b)))
                });
                Item {
                    at: s.at.truncate(),
                    top,
                    shape,
                    look: look(seen, key.accents, ppm),
                    min_reach: if s.singled { MIN_REACH } else { 0.0 },
                    ground,
                }
            })
            .collect();
        items.sort_by(|a, b| a.top.total_cmp(&b.top));
        let mut canvas = Canvas::default();
        let marks = items
            .iter()
            .map(|item| {
                let at = Vec2::new(item.at.x, -item.at.y) * ppm;
                let drawn = item.ground.as_ref().and_then(|(footprint, axes)| {
                    let wide = axes.0.length().max(axes.1.length());
                    let ground = if wide >= DETAILED {
                        Some(&footprint.fine)
                    } else {
                        footprint.small()
                    };
                    Some((ground?, *axes))
                });
                match drawn {
                    Some((ground, axes)) => canvas.ground(at, axes, ground, &item.look, feather),
                    None => canvas.mark(at, &item.shape.outline(ppm, item.min_reach), &item.look, feather),
                }
            })
            .collect();
        // as see-through as asked (shadows and rims too)
        fade(&mut canvas.vertices, key.kept);
        Outlines {
            key,
            revision,
            at: now,
            took: started.elapsed(),
            ppm,
            around,
            reach,
            marks,
            kept: Kept::new(Mesh {
                indices: canvas.indices,
                vertices: canvas.vertices,
                texture_id: Default::default(),
            }),
        }
    }

    /// Whether they are to be redone for a map that now depends on `key`
    /// and `revision`, drawn at `ppm` points per metre, whose frame reaches
    /// `seen` metres from `around`.
    fn stale(&self, key: Key, revision: Revision, ppm: f32, around: Vec2, seen: f32, now: Instant) -> bool {
        let zoom = ppm / self.ppm;
        let age = now.duration_since(self.at);
        // the prims that are there for their kind only count with the
        // option of a kind
        let moved = self.revision.prims.0 != revision.prims.0
            || (key.accents != Accents::default() && self.revision.prims.1 != revision.prims.1)
            || self.revision.shapes != revision.shapes;
        // our height changes all the time in a flight or a fall: it waits,
        // like the zoom
        let lasting = Key { cut: self.key.cut, ..key };
        self.key != lasting
            || !ZOOM_KEPT.contains(&zoom)
            || self.around.distance(around) + seen > self.reach - EARLY
            || (age >= REFRESH && (self.key.cut != key.cut || zoom != 1.0))
            || (age >= MOVES && moved)
    }

    /// The triangles of the prims in `rect`, where `frame` puts them: for a
    /// painter that tints what it paints, which only egui's own shapes take.
    fn mesh(&self, frame: &Frame, rect: Rect) -> Mesh {
        let mut mesh = Mesh::default();
        let kept = self.kept.mesh();
        for mark in &self.marks {
            let (c, r) = (frame.place(pos2(mark.center.x, mark.center.y)), mark.radius * frame.zoom);
            if c.x + r < rect.min.x || c.x - r > rect.max.x || c.y + r < rect.min.y || c.y - r > rect.max.y {
                continue;
            }
            // (the indices of a mark count from the first vertex of all)
            let (first, own) = (mesh.vertices.len() as u32, mark.vertices.start as u32);
            mesh.vertices.extend(kept.vertices[mark.vertices.clone()].iter().map(|v| Vertex {
                pos: frame.place(v.pos),
                uv: v.uv,
                color: v.color,
            }));
            mesh.indices
                .extend(kept.indices[mark.indices.clone()].iter().map(|i| i - own + first));
        }
        mesh
    }
}

/// Where the map's points go on the screen: the anchor, and the turn and
/// zoom of the view since the outlines were made.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame {
    anchor: Pos2,
    east: Vec2,
    south: Vec2,
    zoom: f32,
}

impl Frame {
    /// `View::to_screen` for a point of outlines made at `ppm`.
    fn of(view: &View, anchor: (u32, u32), ppm: f32) -> Frame {
        let zoom = view.ppm / ppm;
        Frame {
            anchor: view.to_screen(anchor.0 as f64, anchor.1 as f64),
            east: Vec2::new(view.cos, -view.sin) * zoom,
            south: Vec2::new(view.sin, view.cos) * zoom,
            zoom,
        }
    }

    fn place(&self, p: Pos2) -> Pos2 {
        pos2(
            self.anchor.x + p.x * self.east.x + p.y * self.south.x,
            self.anchor.y + p.x * self.east.y + p.y * self.south.y,
        )
    }

    /// [`Self::place`] for the renderer, which places the kept outlines.
    fn kept(&self) -> Place {
        Place {
            at: self.anchor,
            x: egui::vec2(self.east.x, self.east.y),
            y: egui::vec2(self.south.x, self.south.y),
        }
    }
}

/// Run `work` away from the frame; at once in a test.
fn away(work: impl FnOnce() + Send + 'static) {
    if cfg!(test) {
        work();
    } else {
        rayon::spawn(work);
    }
}

/// The prims of a mini-map, kept between its frames.
#[derive(Default)]
pub struct Prims {
    outlines: Option<Outlines>,
    /// The next ones, being made away from the frame: the last ones are
    /// drawn until they come.
    next: Option<crossbeam_channel::Receiver<Outlines>>,
    /// Whose buffers of the renderer hold the outlines.
    slot: Slot,
    /// The last triangles handed to a painter that tints (`Outlines::mesh`),
    /// and where: handed again while it is the same.
    shown: Option<(Frame, Rect, Arc<Mesh>)>,
    /// `AURORA_PROFILE`: how many times the outlines were redone since the
    /// last line of the log, the longest that took on the frame (copying
    /// the prims) and away from it, and when the line was written.
    redone: u32,
    copied: Duration,
    longest: Duration,
    logged: Option<Instant>,
}

impl Prims {
    /// Draw the prims of the map under `view` in `rect` of `ui`.
    /// `see_through`: how see-through the prims are (0 solid, 1 gone).
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&mut self, ui: &egui::Ui, rect: Rect, view: &View, world: &World, opts: &MapSettings, see_through: f32, now: Instant) {
        let Some(anchor) = world.main_origin() else {
            *self = Prims::default();
            return;
        };
        let painter = ui.painter_at(rect);
        let feather = 1.0 / painter.pixels_per_point();
        let mut key = Key::of(world, opts, anchor, feather, see_through);
        key.cut = cut_of(world.agent.position.z, self.outlines.as_ref().map(|o| o.key.cut));
        let revision = Revision::of(world);
        let middle = view.to_global(rect.center());
        let around = Vec2::new((middle.0 - anchor.0 as f64) as f32, (middle.1 - anchor.1 as f64) as f32);
        // from the middle of the frame to its corners, in metres
        let seen = rect.size().length() * 0.5 / view.ppm;
        self.take_next();
        let stale = self.next.is_none()
            && self
                .outlines
                .as_ref()
                .is_none_or(|o| o.stale(key, revision, view.ppm, around, seen, now));
        if stale {
            let (reach, ppm) = (seen * 2.0 + MARGIN, view.ppm);
            let started = Instant::now();
            let sketches = sketches(world, key, around, reach, ppm);
            self.copied = self.copied.max(started.elapsed());
            let (done, next) = crossbeam_channel::bounded(1);
            away(move || {
                let _ = done.send(Outlines::made(&sketches, key, revision, around, reach, ppm, feather, now));
            });
            self.next = Some(next);
            // made already, where nothing runs away from the frame
            self.take_next();
        }
        self.log(now);
        let Some(outlines) = &self.outlines else {
            return;
        };
        let frame = Frame::of(view, anchor, outlines.ppm);
        if ui.is_enabled() && !as_shapes() {
            // from the renderer's buffers: nothing of them in the frame
            // but where they go
            self.shown = None;
            aurora_render::ui_kept::paint(&painter, rect, &self.slot, &outlines.kept, frame.kept());
            return;
        }
        // a disabled `Ui` tints what it paints, and a callback is not
        // egui's to tint: the triangles in view, as a shape (and with
        // AURORA_MAP_PRIMS=shapes, as before)
        let mesh = match &self.shown {
            Some((at, within, mesh)) if *at == frame && *within == rect => mesh.clone(),
            _ => {
                let mesh = Arc::new(outlines.mesh(&frame, rect));
                self.shown = Some((frame, rect, mesh.clone()));
                mesh
            }
        };
        if !mesh.is_empty() {
            painter.add(egui::Shape::mesh(mesh));
        }
    }

    /// Take the outlines made away from the frame, once they are.
    fn take_next(&mut self) {
        let Some(next) = &self.next else {
            return;
        };
        match next.try_recv() {
            Ok(outlines) => {
                self.redone += 1;
                self.longest = self.longest.max(outlines.took);
                self.outlines = Some(outlines);
                self.shown = None;
                self.next = None;
            }
            Err(crossbeam_channel::TryRecvError::Empty) => {}
            Err(crossbeam_channel::TryRecvError::Disconnected) => self.next = None,
        }
    }

    /// How often the outlines are redone, every 10 s under `AURORA_PROFILE`.
    fn log(&mut self, now: Instant) {
        static PROFILED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let profiled = *PROFILED.get_or_init(|| std::env::var_os("AURORA_PROFILE").is_some());
        if !profiled || self.logged.is_some_and(|t| now.duration_since(t).as_secs() < 10) {
            return;
        }
        self.logged = Some(now);
        log::info!(
            "map prims: {} outlined, redone {} times since the last line, at most {:.2} ms on the frame and {:.2} ms away from it",
            self.outlines.as_ref().map_or(0, |o| o.marks.len()),
            std::mem::take(&mut self.redone),
            std::mem::take(&mut self.copied).as_secs_f64() * 1e3,
            std::mem::take(&mut self.longest).as_secs_f64() * 1e3,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_see_through_slider_fades_fills_rims_and_shadows_alike() {
        assert_eq!((kept_of(0.0), kept_of(0.5), kept_of(1.0), kept_of(2.0)), (255, 128, 0, 0));
        let vertex = |c: Color32| egui::epaint::Vertex {
            pos: pos2(0.0, 0.0),
            uv: pos2(0.0, 0.0),
            color: c,
        };
        let mut v = [vertex(tint([200, 100, 50], 1.0)), vertex(SHADOW)];
        let solid = v;
        fade(&mut v, u8::MAX);
        assert_eq!(v, solid, "solid: as they are");
        fade(&mut v, 128);
        assert_eq!(v[0].color.a(), 128);
        let colour = v[0].color.to_srgba_unmultiplied();
        let near = colour.iter().zip([200u8, 100, 50]).all(|(a, b)| a.abs_diff(b) <= 1);
        assert!(near, "the same colour, but for rounding: {colour:?}");
        assert_eq!(v[1].color.a(), 39, "the shadow too");
    }
    use std::f32::consts::FRAC_PI_2;

    fn near(a: Vec2, b: Vec2) -> bool {
        a.distance(b) < 1e-3
    }

    /// The corners of a shape's outline at one point per metre, without the
    /// least sizes getting in the way of a shape in metres.
    fn corners(shape: &Shape) -> Vec<Vec2> {
        shape.outline(1.0, 0.0).points().to_vec()
    }

    fn has(points: &[Vec2], p: Vec2) -> bool {
        points.iter().any(|q| near(*q, p))
    }

    #[test]
    fn the_outlines_are_kept_by_the_renderer_unless_a_launch_asks_for_the_old_way() {
        assert_eq!(way_of(None), Way::Kept);
        assert_eq!(way_of(Some("shapes")), Way::Shapes);
        assert_eq!(way_of(Some("alt")), Way::Alternate);
        assert_eq!(way_of(Some("1")), Way::Kept);
    }

    /// Whether `p` is inside the convex outline, its sides included.
    fn holds(points: &[Vec2], p: Vec2) -> bool {
        let n = points.len();
        let turns: Vec<f32> = (0..n).map(|i| (points[(i + 1) % n] - points[i]).perp_dot(p - points[i])).collect();
        turns.iter().all(|t| *t >= -1e-3) || turns.iter().all(|t| *t <= 1e-3)
    }

    #[test]
    fn a_box_is_drawn_turned_like_the_object() {
        // 10 m east-west, 4 m north-south, turned a quarter: 4 by 10
        let flat = Shape::of(Outline::Block, Vec3::new(10.0, 4.0, 3.0), Quat::IDENTITY);
        let turned = Shape::of(Outline::Block, Vec3::new(10.0, 4.0, 3.0), Quat::from_rotation_z(FRAC_PI_2));
        let (flat_points, turned_points) = (corners(&flat), corners(&turned));
        assert_eq!((flat_points.len(), turned_points.len()), (4, 4));
        // (x east, y south)
        assert!(has(&flat_points, Vec2::new(5.0, 2.0)) && has(&flat_points, Vec2::new(-5.0, -2.0)));
        assert!(has(&turned_points, Vec2::new(2.0, 5.0)) && has(&turned_points, Vec2::new(-2.0, -5.0)));
        assert!((flat.half_height - 1.5).abs() < 1e-4);
        // a diagonal one keeps its corners where the object has them
        let diagonal = Shape::of(Outline::Block, Vec3::new(10.0, 4.0, 3.0), Quat::from_rotation_z(0.5));
        let corner = Quat::from_rotation_z(0.5) * Vec3::new(5.0, 2.0, 0.0);
        assert!(has(&corners(&diagonal), Vec2::new(corner.x, -corner.y)));
    }

    #[test]
    fn a_box_lying_on_its_side_covers_the_ground_of_its_height() {
        // a mesh exported with another up axis: 10 x 0.2 x 3, laid on its back
        let laid = Shape::of(Outline::Block, Vec3::new(10.0, 0.2, 3.0), Quat::from_rotation_x(FRAC_PI_2));
        let points = corners(&laid);
        assert_eq!(points.len(), 4);
        assert!(has(&points, Vec2::new(5.0, 1.5)) && has(&points, Vec2::new(-5.0, -1.5)));
        assert!((laid.half_height - 0.1).abs() < 1e-4);
    }

    #[test]
    fn a_tilted_box_covers_all_its_corners() {
        let rotation = Quat::from_euler(glam::EulerRot::XYZ, 0.6, 0.4, 1.1);
        let scale = Vec3::new(6.0, 3.0, 4.0);
        let points = corners(&Shape::of(Outline::Block, scale, rotation));
        assert_eq!(points.len(), 6);
        let mut on_the_rim = 0;
        for i in 0..8 {
            let corner = Vec3::new(
                if i & 1 == 0 { -0.5 } else { 0.5 },
                if i & 2 == 0 { -0.5 } else { 0.5 },
                if i & 4 == 0 { -0.5 } else { 0.5 },
            );
            let world = rotation * (corner * scale);
            let p = Vec2::new(world.x, -world.y);
            assert!(holds(&points, p), "corner {i} is outside");
            on_the_rim += has(&points, p) as usize;
        }
        // six of the eight corners are on the outline, two are inside it
        assert_eq!(on_the_rim, 6);
    }

    #[test]
    fn a_wall_seen_from_above_keeps_a_line() {
        // 12 m long, 10 cm thick, at 2 points per metre: 24 points by 0.2
        let wall = Shape::of(Outline::Block, Vec3::new(12.0, 0.1, 3.0), Quat::from_rotation_z(0.3));
        let poly = wall.outline(2.0, 0.0);
        let mut grown = [Vec2::ZERO; MAX_POINTS];
        let inside = miters(poly.points(), None, &mut grown);
        assert_eq!(poly.len, 4);
        assert!((inside - MIN_HALF).abs() < 1e-3, "{inside}");
        assert!((poly.reach() - 12.0f32.hypot(MIN_HALF)).abs() < 1e-2);
        // a speck is a square that shows
        let speck = Shape::of(Outline::Block, Vec3::splat(0.01), Quat::IDENTITY).outline(1.0, 0.0);
        assert_eq!(speck.len, 4);
        assert!((speck.reach() - MIN_HALF * 2.0f32.sqrt()).abs() < 1e-3);
        // ours reaches further, whatever its shape
        let ours = Shape::of(Outline::Block, Vec3::splat(0.01), Quat::IDENTITY).outline(1.0, MIN_REACH);
        assert!((ours.reach() - MIN_REACH).abs() < 1e-3);
    }

    #[test]
    fn a_cylinder_is_a_disc_and_a_bar_when_it_lies_down() {
        // standing: a circle of its radius
        let standing = Shape::of(Outline::Drum, Vec3::new(8.0, 8.0, 20.0), Quat::IDENTITY);
        let disc = standing.outline(4.0, 0.0);
        assert!(disc.len >= 16);
        assert!(disc.points().iter().all(|p| (p.length() - 16.0).abs() < 1e-2));
        assert!((standing.half_height - 10.0).abs() < 1e-4);
        // lying east-west: 20 m long, 8 m wide, flat ends seen from above
        let lying = Shape::of(Outline::Drum, Vec3::new(8.0, 8.0, 20.0), Quat::from_rotation_y(FRAC_PI_2));
        let bar = corners(&lying);
        assert_eq!(bar.len(), 4);
        assert!(has(&bar, Vec2::new(10.0, 4.0)) && has(&bar, Vec2::new(-10.0, -4.0)));
        assert!((lying.half_height - 4.0).abs() < 1e-4);
        // leaning: its two discs and the sides between them
        let leaning = Shape::of(Outline::Drum, Vec3::new(8.0, 8.0, 20.0), Quat::from_rotation_y(0.6));
        let outline = leaning.outline(4.0, 0.0);
        let points = outline.points();
        let reach_east = points.iter().map(|p| p.x).fold(0.0, f32::max) / 4.0;
        // the top disc, 10 m along the axis, and its rim
        let expected = 10.0 * 0.6f32.sin() + 4.0 * 0.6f32.cos();
        assert!((reach_east - expected).abs() < 0.05, "{reach_east} for {expected}");
        assert!(points.iter().all(|p| p.y.abs() <= 16.0 + 1e-2));
        // convex around its centre
        assert!(points.iter().all(|p| holds(points, *p * 0.5)));
    }

    #[test]
    fn a_sphere_is_the_oval_of_its_three_sizes() {
        let ball = Shape::of(Outline::Ball, Vec3::new(6.0, 2.0, 4.0), Quat::from_rotation_x(FRAC_PI_2));
        let outline = ball.outline(4.0, 0.0);
        // x stays east, its height of 4 lies north-south
        let (east, south) = (
            outline.points().iter().map(|p| p.x).fold(0.0, f32::max) / 4.0,
            outline.points().iter().map(|p| p.y).fold(0.0, f32::max) / 4.0,
        );
        assert!((east - 3.0).abs() < 1e-2 && (south - 2.0).abs() < 1e-2, "{east} {south}");
        assert!((ball.half_height - 1.0).abs() < 1e-4);
    }

    #[test]
    fn the_colour_follows_the_owner_then_the_accented_kinds() {
        let none = Accents::default();
        let all = Accents {
            physical: true,
            scripted: true,
            temporary: true,
        };
        let is = |flags: u32, accents: Accents, tone: &Tone| std::ptr::eq(tone_of(flags, accents), tone);
        let (you, group) = (FLAGS_OBJECT_YOU_OWNER, FLAGS_OBJECT_YOU_OWNER | FLAGS_OBJECT_GROUP_OWNED);
        assert!(is(0, none, &OTHERS) && is(you, none, &YOURS) && is(group, none, &GROUPS));
        // a group's object we do not own is someone else's
        assert!(is(FLAGS_OBJECT_GROUP_OWNED, none, &OTHERS));
        // the kinds only count when their option is on
        assert!(is(you | FLAGS_SCRIPTED | FLAGS_USE_PHYSICS, none, &YOURS));
        assert!(is(FLAGS_SCRIPTED, all, &ACCENTED));
        // physical wins over scripted, temporary over both
        assert!(is(you | FLAGS_SCRIPTED | FLAGS_USE_PHYSICS, all, &YOUR_PHYSICAL));
        assert!(is(FLAGS_SCRIPTED | FLAGS_USE_PHYSICS, all, &OTHER_PHYSICAL));
        assert!(is(you | FLAGS_USE_PHYSICS | FLAGS_TEMPORARY_ON_REZ, all, &ACCENTED));
        assert!(all.any(FLAGS_TEMPORARY_ON_REZ) && !none.any(FLAGS_TEMPORARY_ON_REZ) && !all.any(you));
    }

    #[test]
    fn a_wall_is_lighter_than_a_floor_and_casts_a_longer_shadow() {
        let seen = |height: f32| Seen {
            flags: 0,
            sunk: false,
            ghost: false,
            deep: 0.0,
            height,
            side: 8.0,
        };
        let (floor, wall) = (look(seen(0.2), Accents::default(), 2.0), look(seen(4.0), Accents::default(), 2.0));
        assert_eq!(floor.fill, tint(OTHERS.low, 1.0));
        assert_eq!(wall.fill, tint(OTHERS.high, 1.0));
        assert_eq!(floor.shadow, 0.0);
        assert!((wall.shadow - 2.4).abs() < 1e-4);
        // the shadow stops growing, and a zoom far out has none
        assert_eq!(look(seen(40.0), Accents::default(), 2.0).shadow, SHADOW_SPAN.end);
        assert_eq!(look(seen(4.0), Accents::default(), 0.25).shadow, 0.0);
    }

    #[test]
    fn large_phantom_sunk_and_overhead_prims_show_what_they_are() {
        let plain = Seen {
            flags: 0,
            sunk: false,
            ghost: false,
            deep: 0.0,
            height: 4.0,
            side: 8.0,
        };
        let at = |seen: Seen| look(seen, Accents::default(), 2.0);
        let solid = at(plain);
        assert_eq!(solid.fill.a(), 255);
        // a platform of 64 m lets the map show through, its rim stays
        let platform = at(Seen { side: 64.0, ..plain });
        assert!(platform.fill.a() < 100 && platform.edge.a() > 170);
        // a phantom prim is fainter and casts nothing
        let phantom = at(Seen {
            flags: FLAGS_PHANTOM,
            ..plain
        });
        assert_eq!(phantom.fill.a(), 90);
        assert_eq!(phantom.shadow, 0.0);
        // under the water it takes the colour of the deep
        let sunk = at(Seen { sunk: true, ..plain });
        assert!(sunk.fill.b() > sunk.fill.r() && sunk.fill.r() < solid.fill.r());
        // above our head: a faint fill, a rim, no shadow
        let ghost = at(Seen { ghost: true, ..plain });
        assert!(ghost.fill.a() < 40 && ghost.edge.a() > 130 && ghost.shadow == 0.0);
        // a floor below ours is as solid as ours; the ground seen from a
        // tower steps back, darker, without a shadow, and still reads
        assert_eq!(at(Seen { deep: 6.0, ..plain }), solid);
        let halfway = at(Seen { deep: 28.0, ..plain });
        let ground = at(Seen { deep: 60.0, ..plain });
        assert!(halfway.fill.a() < 255 && halfway.fill.a() > ground.fill.a());
        assert!(halfway.shadow > 0.0 && halfway.shadow < solid.shadow);
        assert_eq!((ground.fill.a(), ground.shadow), (128, 0.0));
        assert!(ground.fill.r() < solid.fill.r() && ground.edge.a() > 80);
    }

    #[test]
    fn what_no_one_can_build_here_is_scenery() {
        let second_life = crate::build::MAX_PRIM_SCALE;
        // a platform as large as a prim can be built, and one a float's
        // breadth past it
        assert!(!scenery(Vec3::new(64.0, 64.0, 0.5), second_life));
        assert!(!scenery(Vec3::new(64.004, 10.0, 0.5), second_life));
        // a region surround, a sea and a pillar, megaprims of old
        assert!(scenery(Vec3::new(640.0, 340.0, 10.0), second_life));
        assert!(scenery(Vec3::new(256.0, 256.0, 0.5), second_life));
        assert!(scenery(Vec3::new(2.0, 2.0, 100.0), second_life));
        // an OpenSim region where prims of 256 m can be built keeps its sea
        assert!(!scenery(Vec3::new(256.0, 256.0, 0.5), 256.0));
        assert!(scenery(Vec3::new(640.0, 340.0, 10.0), 256.0));
    }

    #[test]
    fn the_triangles_of_a_prim_stay_inside_its_own_vertices() {
        let look = Look {
            fill: tint(OTHERS.high, 1.0),
            edge: tint(OTHERS.edge, 1.0),
            shadow: 2.0,
        };
        let mut canvas = Canvas::default();
        let mut marks = Vec::new();
        // a speck, a wall and a house, each with its own detail
        for (scale, ppm) in [
            (Vec3::splat(0.5), 1.0),
            (Vec3::new(12.0, 0.1, 3.0), 2.0),
            (Vec3::new(12.0, 9.0, 3.0), 2.0),
        ] {
            let poly = Shape::of(Outline::Block, scale, Quat::from_rotation_z(0.4)).outline(ppm, 0.0);
            marks.push(canvas.mark(Vec2::new(100.0, -40.0), &poly, &look, 1.0));
        }
        let counts: Vec<usize> = marks.iter().map(|m| m.vertices.len()).collect();
        // dot: two rings and a centre; wall: the same under its shadow;
        // house: its shadow, three rings and a centre
        assert_eq!(counts, [9, 9 + 9, 9 + 13]);
        for mark in &marks {
            let indices = &canvas.indices[mark.indices.clone()];
            assert!(indices.len().is_multiple_of(3) && indices.iter().all(|i| mark.vertices.contains(&(*i as usize))));
            let far = canvas.vertices[mark.vertices.clone()]
                .iter()
                .map(|v| Vec2::new(v.pos.x, v.pos.y).distance(mark.center))
                .fold(0.0, f32::max);
            assert!(far <= mark.radius + 1.0, "{far} past {}", mark.radius);
        }
        // the rim of the house is one point and a quarter inside its side
        let house = &canvas.vertices[marks[2].vertices.clone()];
        assert_eq!(house.last().unwrap().color, look.fill);
        assert!(house.iter().any(|v| v.color == look.edge));
        assert!(house.iter().any(|v| v.color == Color32::TRANSPARENT));
    }

    #[test]
    fn the_outlines_are_placed_where_the_map_puts_their_place() {
        // a view turned, zoomed and off-centre, and outlines made at another zoom
        let anchor = (256000u32, 256000u32);
        let view = View::new(pos2(300.0, 200.0), (256128.0, 256100.0), 3.0, 0.7);
        let frame = Frame::of(&view, anchor, 2.5);
        for (east, north) in [(0.0f32, 0.0f32), (128.0, 100.0), (40.5, 220.25), (-12.0, 300.0)] {
            // in the outlines: points east and south of the anchor
            let placed = frame.place(pos2(east * 2.5, -north * 2.5));
            let expected = view.to_screen(anchor.0 as f64 + east as f64, anchor.1 as f64 + north as f64);
            assert!((placed - expected).length() < 0.05, "{placed:?} for {expected:?}");
            // the renderer places the kept outlines on the same spot
            assert_eq!(frame.kept().of(pos2(east * 2.5, -north * 2.5)), placed);
        }
        assert!((frame.zoom - 1.2).abs() < 1e-6);
    }

    mod in_a_world {
        use super::super::*;
        use super::near;
        use aurora_net::objects::ObjectUpdate;
        use aurora_prim::params::LL_PCODE_VOLUME;

        /// A box in the world, from the demo's HUD prim.
        fn prim(local_id: u32, position: Vec3, scale: Vec3, flags: u32) -> ObjectUpdate {
            let mut u = crate::demo::hud::object(32, false);
            (u.local_id, u.full_id) = (local_id, uuid::Uuid::from_u128(local_id as u128));
            (u.pcode, u.parent_id, u.state) = (LL_PCODE_VOLUME, 0, 0);
            (u.position, u.rotation, u.scale, u.update_flags) = (position, Quat::IDENTITY, scale, flags);
            u
        }

        fn world() -> World {
            let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            world.main_region = Some(aurora_net::origin_to_handle(256000, 256000));
            world.agent.position = Vec3::new(128.0, 128.0, 22.0);
            world
        }

        fn outlines(world: &World, accents: Accents, around: Vec2, reach: f32) -> Outlines {
            let key = Key {
                anchor: (256000, 256000),
                accents,
                cut: (world.agent.position.z / CUT_STEP).round() as i32,
                water: 0,
                feather: 1.0f32.to_bits(),
                kept: u8::MAX,
                largest: world.prim_limits().max.to_bits(),
            };
            Outlines::of(world, key, Revision::of(world), around, reach, 2.0, 1.0, Instant::now())
        }

        #[test]
        fn the_outlines_are_redone_only_for_what_the_map_shows() {
            let mut world = world();
            let region = world.main_region.unwrap();
            world
                .objects
                .upsert(region, prim(1, Vec3::new(120.0, 120.0, 22.0), Vec3::new(8.0, 6.0, 3.0), 0));
            world
                .objects
                .upsert(region, prim(2, Vec3::new(125.0, 120.0, 22.0), Vec3::splat(0.5), FLAGS_SCRIPTED));
            world.objects.refresh_labelled();
            let around = Vec2::new(128.0, 128.0);
            let made = outlines(&world, Accents::default(), around, 100.0);
            let (key, at) = (made.key, made.at);
            let scripted = Key {
                accents: Accents {
                    scripted: true,
                    ..Default::default()
                },
                ..key
            };
            let later = |ms: u64| at + Duration::from_millis(ms);
            let stale = |world: &World, key: Key, ppm: f32, around: Vec2, ms: u64| {
                made.stale(key, Revision::of(world), ppm, around, 30.0, later(ms))
            };
            // nothing changed: kept for as long as it takes
            assert!(!stale(&world, key, 2.0, around, 60_000));
            // an option of the map, at once
            assert!(stale(&world, scripted, 2.0, around, 0));
            // the zoom: scaled for a moment, then redone; at once past a tenth
            assert!(!stale(&world, key, 2.1, around, 50));
            assert!(stale(&world, key, 2.1, around, 100));
            assert!(stale(&world, key, 2.5, around, 0));
            // our height: a step waits like the zoom
            let higher = Key { cut: key.cut + 1, ..key };
            assert!(!stale(&world, higher, 2.0, around, 50));
            assert!(stale(&world, higher, 2.0, around, 100));
            // a walk inside what is outlined keeps it, one that leaves it does not
            assert!(!stale(&world, key, 2.0, around + Vec2::new(60.0, 0.0), 60_000));
            assert!(stale(&world, key, 2.0, around + Vec2::new(80.0, 0.0), 0));
            // a text on the house changes nothing for the map
            let house = world.objects.index_of(&crate::world::objects::ObjKey { region, local_id: 1 });
            let small = world.objects.index_of(&crate::world::objects::ObjKey { region, local_id: 2 });
            world.objects.get_mut(house.unwrap()).unwrap().text = "open".into();
            world.objects.refresh_labelled();
            assert!(!stale(&world, key, 2.0, around, 60_000));
            // someone's small scripted prim that moves: only with its option
            world.objects.get_mut(small.unwrap()).unwrap().position.x = 126.0;
            world.objects.refresh_labelled();
            assert!(!stale(&world, key, 2.0, around, 60_000));
            let with_option = outlines(&world, scripted.accents, around, 100.0);
            world.objects.get_mut(small.unwrap()).unwrap().position.x = 127.0;
            world.objects.refresh_labelled();
            let now = with_option.at + MOVES;
            assert!(with_option.stale(scripted, Revision::of(&world), 2.0, around, 30.0, now));
            // the house that moves: redone, at most four times a second
            world.objects.get_mut(house.unwrap()).unwrap().position.x = 121.0;
            world.objects.refresh_labelled();
            assert!(!stale(&world, key, 2.0, around, 240));
            assert!(stale(&world, key, 2.0, around, 250));
        }

        #[test]
        fn a_house_of_small_walls_is_outlined_when_the_zoom_shows_them() {
            let mut world = world();
            let region = world.main_region.unwrap();
            // someone's house, turned a quarter: a floor of 3 m and two
            // walls 6 m apart linked to it, none past 7.5 m alone
            let mut floor = prim(1, Vec3::new(120.0, 120.0, 21.0), Vec3::new(3.0, 3.0, 0.2), 0);
            floor.rotation = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
            world.objects.upsert(region, floor);
            for (local_id, x) in [(2, 3.0), (3, -3.0)] {
                let mut wall = prim(local_id, Vec3::new(x, 0.0, 1.5), Vec3::new(0.2, 4.0, 3.0), 0);
                wall.parent_id = 1;
                world.objects.upsert(region, wall);
            }
            // and one of their walls a few metres long, linked to nothing
            world
                .objects
                .upsert(region, prim(4, Vec3::new(130.0, 120.0, 22.0), Vec3::new(0.2, 4.0, 3.0), 0));
            world.objects.refresh_labelled();
            let around = Vec2::new(128.0, 128.0);
            let mut places: Vec<(i32, i32)> = outlines(&world, Accents::default(), around, 60.0)
                .marks
                .iter()
                .map(|m| ((m.center.x / 2.0).round() as i32, (-m.center.y / 2.0).round() as i32))
                .collect();
            places.sort_unstable();
            // the walls follow the root's quarter turn: north and south of it
            assert_eq!(places, [(120, 117), (120, 120), (120, 123)]);
            // from far out a wall would be a speck: only what reads is drawn
            let key = Key {
                anchor: (256000, 256000),
                accents: Accents::default(),
                cut: 44,
                water: 0,
                feather: 1.0f32.to_bits(),
                kept: u8::MAX,
                largest: crate::build::MAX_PRIM_SCALE.to_bits(),
            };
            let far_out = Outlines::of(&world, key, Revision::default(), around, 60.0, 0.125, 1.0, Instant::now());
            assert!(far_out.marks.is_empty());
        }

        const MESH: uuid::Uuid = uuid::Uuid::from_u128(0xfee7);

        /// Someone's mesh of 20 m, from the box above.
        fn mesh(local_id: u32, rotation: Quat) -> ObjectUpdate {
            let mut u = prim(local_id, Vec3::new(120.0, 120.0, 22.0), Vec3::new(20.0, 20.0, 4.0), 0);
            let sculpt = aurora_prim::SculptParams {
                texture: MESH,
                sculpt_type: aurora_prim::params::LL_SCULPT_TYPE_MESH,
            };
            (u.volume.sculpt, u.extra.sculpt, u.rotation) = (Some(sculpt), Some(sculpt), rotation);
            u
        }

        /// The scene holds the mesh, an L along the west and south sides
        /// of its box: the footprints asked for are made, here at once.
        fn make_footprints(world: &mut World) {
            use crate::scene::meshes::NoFaces;
            use aurora_assets::mesh::MeshFace;
            let bar = |low: [f32; 2], high: [f32; 2]| MeshFace {
                positions: vec![
                    [low[0], low[1], 0.0],
                    [high[0], low[1], 0.0],
                    [high[0], high[1], 0.5],
                    [low[0], high[1], 0.5],
                ],
                indices: vec![0, 1, 2, 0, 2, 3],
                ..MeshFace::default()
            };
            let faces = move || Ok(vec![bar([-0.5, -0.5], [-0.25, 0.5]), bar([-0.25, -0.5], [0.5, -0.25])]);
            let now = Instant::now();
            world.footprints.refresh(now, |_| Some((3, faces)), |job| job());
            world
                .footprints
                .refresh(now, |_| -> Option<(u8, fn() -> Result<Vec<MeshFace>, NoFaces>)> { None }, |_| {});
        }

        /// Whether the fill of a mark covers the place `east` and `north`
        /// metres of the anchor (a prim of 20 m lets a little of the map
        /// through; a shadow or a soft side much more).
        fn solid_at(o: &Outlines, east: f32, north: f32) -> bool {
            let p = Vec2::new(east, -north) * o.ppm;
            let mesh = o.kept.mesh();
            o.marks.iter().any(|mark| {
                mesh.indices[mark.indices.clone()].as_chunks::<3>().0.iter().any(|t| {
                    let corners = t.map(|i| mesh.vertices[i as usize]);
                    let [a, b, c] = corners.map(|v| Vec2::new(v.pos.x, v.pos.y));
                    let turns = [(b - a).perp_dot(p - a), (c - b).perp_dot(p - b), (a - c).perp_dot(p - c)];
                    corners.iter().all(|v| v.color.a() >= 200) && (turns.iter().all(|t| *t >= 0.0) || turns.iter().all(|t| *t <= 0.0))
                })
            })
        }

        #[test]
        fn a_mesh_is_drawn_as_the_ground_it_covers_once_that_is_known() {
            let mut world = world();
            let region = world.main_region.unwrap();
            world.objects.upsert(region, mesh(1, Quat::IDENTITY));
            world.objects.refresh_labelled();
            let around = Vec2::new(128.0, 128.0);
            // (east, north): in its west bar, in its south bar, in the
            // corner the L leaves empty
            let (west, south, empty) = ((112.5, 122.0), (122.0, 112.5), (125.0, 125.0));
            // nothing known of it yet: its box, and its footprint asked for
            let before = outlines(&world, Accents::default(), around, 60.0);
            assert_eq!(before.marks.len(), 1);
            assert!(solid_at(&before, west.0, west.1) && solid_at(&before, south.0, south.1));
            assert!(solid_at(&before, empty.0, empty.1));
            make_footprints(&mut world);
            // which the map hears of: it is drawn again
            assert_ne!(Revision::of(&world), before.revision);
            assert!(before.stale(before.key, Revision::of(&world), 2.0, around, 30.0, before.at + MOVES));
            let after = outlines(&world, Accents::default(), around, 60.0);
            assert_eq!(after.marks.len(), 1);
            assert!(solid_at(&after, west.0, west.1) && solid_at(&after, south.0, south.1));
            assert!(!solid_at(&after, empty.0, empty.1), "the garden inside the L is not the house");
            // turned a quarter with the object: the L opens to the north-west
            let mut world = self::world();
            world
                .objects
                .upsert(region, mesh(1, Quat::from_rotation_z(std::f32::consts::FRAC_PI_2)));
            world.objects.refresh_labelled();
            outlines(&world, Accents::default(), around, 60.0);
            make_footprints(&mut world);
            let turned = outlines(&world, Accents::default(), around, 60.0);
            assert!(solid_at(&turned, 127.5, 122.0) && solid_at(&turned, 122.0, 112.5));
            assert!(!solid_at(&turned, 115.0, 125.0) && solid_at(&turned, 127.5, 127.5));
            // from far out it is a few points wide: a box like any prim
            let far = Outlines::of(&world, turned.key, Revision::of(&world), around, 60.0, 0.25, 1.0, Instant::now());
            assert!(far.marks.len() == 1 && solid_at(&far, 118.0, 122.0));
        }

        #[test]
        fn a_mesh_that_leans_keeps_its_box() {
            let mut world = world();
            let region = world.main_region.unwrap();
            // tipped 45 degrees: none of its axes is the way up
            world
                .objects
                .upsert(region, mesh(1, Quat::from_rotation_x(std::f32::consts::FRAC_PI_4)));
            world.objects.refresh_labelled();
            let around = Vec2::new(128.0, 128.0);
            outlines(&world, Accents::default(), around, 60.0);
            make_footprints(&mut world);
            assert_eq!(world.footprints.revision(), 0, "no footprint is asked for");
            let o = outlines(&world, Accents::default(), around, 60.0);
            assert!(solid_at(&o, 125.0, 122.0) && solid_at(&o, 115.0, 118.0));
        }

        #[test]
        fn the_ground_seen_from_a_tower_steps_back() {
            let mut world = world();
            let region = world.main_region.unwrap();
            let big = Vec3::new(8.0, 6.0, 3.0);
            world.objects.upsert(region, prim(1, Vec3::new(120.0, 120.0, 21.0), big, 0));
            world.objects.upsert(region, prim(2, Vec3::new(130.0, 120.0, 81.0), big, 0));
            world.objects.refresh_labelled();
            let around = Vec2::new(128.0, 128.0);
            let alpha = |o: &Outlines| -> Vec<u8> {
                // the fill of a mark is its last vertex, at its centre
                o.marks
                    .iter()
                    .map(|m| o.kept.mesh().vertices[m.vertices.end - 1].color.a())
                    .collect()
            };
            // from the ground: the house is solid, the one 60 m up a ghost
            let ground = outlines(&world, Accents::default(), around, 60.0);
            assert_eq!(alpha(&ground)[0], 255);
            assert!(alpha(&ground)[1] < 40);
            // from the upper one: it is solid, the ground has stepped back
            world.agent.position.z = 83.5;
            let tower = outlines(&world, Accents::default(), around, 60.0);
            assert_eq!(alpha(&tower), [128, 255]);
        }

        #[test]
        fn our_height_keeps_its_step_while_it_wavers() {
            // 22.0 m is step 44; the next one starts at 22.25 m
            assert_eq!(cut_of(22.0, None), 44);
            assert_eq!(cut_of(22.3, None), 45);
            // from step 44, a hover around 22.25 m stays on it
            assert_eq!(cut_of(22.3, Some(44)), 44);
            assert_eq!(cut_of(22.2, Some(45)), 45);
            // a real change of height takes the new step
            assert_eq!(cut_of(22.4, Some(44)), 45);
            assert_eq!(cut_of(30.0, Some(44)), 60);
        }

        #[test]
        fn the_prims_outlined_are_those_of_the_legacy_map_around_the_frame() {
            let mut world = world();
            let region = world.main_region.unwrap();
            let (big, small) = (Vec3::new(8.0, 6.0, 3.0), Vec3::splat(0.5));
            // someone's house and their small prim, our small prim, a
            // scripted one, a house far away, one in the sky
            world.objects.upsert(region, prim(1, Vec3::new(120.0, 120.0, 22.0), big, 0));
            world.objects.upsert(region, prim(2, Vec3::new(125.0, 120.0, 22.0), small, 0));
            world
                .objects
                .upsert(region, prim(3, Vec3::new(130.0, 120.0, 22.0), small, FLAGS_OBJECT_YOU_OWNER));
            world
                .objects
                .upsert(region, prim(4, Vec3::new(135.0, 120.0, 22.0), small, FLAGS_SCRIPTED));
            world.objects.upsert(region, prim(5, Vec3::new(240.0, 20.0, 22.0), big, 0));
            world.objects.upsert(region, prim(6, Vec3::new(120.0, 130.0, 900.0), big, 0));
            let around = Vec2::new(128.0, 128.0);
            let places = |o: &Outlines| {
                let mut at: Vec<i32> = o.marks.iter().map(|m| (m.center.x / 2.0).round() as i32).collect();
                at.sort_unstable();
                at
            };
            // points east of the anchor, at 2 points per metre
            assert_eq!(places(&outlines(&world, Accents::default(), around, 60.0)), [120, 130]);
            let scripted = Accents {
                scripted: true,
                ..Default::default()
            };
            assert_eq!(places(&outlines(&world, scripted, around, 60.0)), [120, 130, 135]);
            // a wider frame takes the far house in, never the one in the sky
            assert_eq!(places(&outlines(&world, Accents::default(), around, 400.0)), [120, 130, 240]);
            // ours is drawn at least five points wide
            let ours = outlines(&world, Accents::default(), Vec2::new(130.0, 120.0), 2.0);
            assert_eq!(ours.marks.len(), 1);
            assert!(ours.marks[0].radius >= MIN_REACH);
        }

        #[test]
        fn scenery_is_left_out_and_another_limit_redoes_the_outlines() {
            let mut world = world();
            let region = world.main_region.unwrap();
            // a platform of 64 m under our feet; a region surround of old in
            // three pieces overlapping over us (#6337); our own sea of old
            let platform = prim(1, Vec3::new(128.0, 128.0, 21.0), Vec3::new(64.0, 64.0, 0.5), 0);
            world.objects.upsert(region, platform);
            let (wide, deep) = (Vec3::new(640.0, 340.0, 10.0), Vec3::new(340.0, 640.0, 10.0));
            for (local_id, x, scale) in [(2, 20.0, wide), (3, 236.0, wide), (4, 128.0, deep)] {
                world.objects.upsert(region, prim(local_id, Vec3::new(x, 128.0, 22.0), scale, 0));
            }
            let sea = prim(
                5,
                Vec3::new(128.0, 128.0, 20.0),
                Vec3::new(256.0, 256.0, 0.5),
                FLAGS_OBJECT_YOU_OWNER,
            );
            world.objects.upsert(region, sea);
            world.objects.refresh_labelled();
            let around = Vec2::new(128.0, 128.0);
            let o = outlines(&world, Accents::default(), around, 400.0);
            assert_eq!(o.marks.len(), 1);
            assert!(near(o.marks[0].center, Vec2::new(256.0, -256.0)), "{:?}", o.marks[0].center);
            // a region where larger prims can be built: outlined again
            assert!(!o.stale(o.key, Revision::of(&world), 2.0, around, 30.0, o.at));
            let larger = Key {
                largest: 256.0f32.to_bits(),
                ..o.key
            };
            assert!(o.stale(larger, Revision::of(&world), 2.0, around, 30.0, o.at));
        }

        #[test]
        fn a_child_follows_its_root_and_what_is_worn_is_left_out() {
            let mut world = world();
            let region = world.main_region.unwrap();
            let big = Vec3::new(8.0, 6.0, 3.0);
            // a small root turned a quarter, a large child 10 m along its x
            let mut root = prim(1, Vec3::new(100.0, 100.0, 22.0), Vec3::splat(0.5), 0);
            root.rotation = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
            let mut child = prim(2, Vec3::new(10.0, 0.0, 0.0), big, 0);
            child.parent_id = 1;
            // an avatar and the large prim it wears
            let mut avatar = prim(3, Vec3::new(100.0, 90.0, 22.0), Vec3::new(0.5, 0.5, 1.9), 0);
            avatar.pcode = aurora_prim::params::LL_PCODE_LEGACY_AVATAR;
            let mut worn = prim(4, Vec3::ZERO, big, 0);
            worn.parent_id = 3;
            for u in [root, child, avatar, worn] {
                world.objects.upsert(region, u);
            }
            let o = outlines(&world, Accents::default(), Vec2::new(100.0, 100.0), 60.0);
            assert_eq!(o.marks.len(), 1);
            // 10 m north of the root: (100, 110), y to the south in points
            assert!(near(o.marks[0].center, Vec2::new(200.0, -220.0)), "{:?}", o.marks[0].center);
            // and turned with it: 6 m east-west, 8 m north-south
            let xs = o.kept.mesh().vertices.iter().map(|v| v.pos.x);
            let width = xs.clone().fold(f32::MIN, f32::max) - xs.fold(f32::MAX, f32::min);
            assert!((width - 12.0).abs() < 4.5, "{width}");
        }

        #[test]
        fn a_roof_lies_over_its_floor_and_a_platform_overhead_is_a_ghost() {
            let mut world = world();
            let region = world.main_region.unwrap();
            let slab = Vec3::new(10.0, 10.0, 0.2);
            // listed out of order: a roof 5 m up, a floor under our feet, a
            // platform 40 m up
            world.objects.upsert(region, prim(1, Vec3::new(128.0, 128.0, 27.0), slab, 0));
            world.objects.upsert(region, prim(2, Vec3::new(128.0, 128.0, 21.0), slab, 0));
            world.objects.upsert(region, prim(3, Vec3::new(128.0, 128.0, 62.0), slab, 0));
            let o = outlines(&world, Accents::default(), Vec2::new(128.0, 128.0), 60.0);
            assert_eq!(o.marks.len(), 3);
            let fill = |mark: &Mark| o.kept.mesh().vertices[mark.vertices.end - 1].color;
            // the floor first, solid; the roof and the platform over it, as ghosts
            assert_eq!(fill(&o.marks[0]).a(), 255);
            assert!(fill(&o.marks[1]).a() < 40 && fill(&o.marks[2]).a() < 40);
            // once we stand on the roof, it is solid too
            world.agent.position.z = 28.0;
            let o = outlines(&world, Accents::default(), Vec2::new(128.0, 128.0), 60.0);
            let fill = |mark: &Mark| o.kept.mesh().vertices[mark.vertices.end - 1].color;
            assert_eq!((fill(&o.marks[0]).a(), fill(&o.marks[1]).a()), (255, 255));
            assert!(fill(&o.marks[2]).a() < 40);
        }

        #[test]
        fn only_the_prims_in_the_frame_are_placed() {
            let mut world = world();
            let region = world.main_region.unwrap();
            let big = Vec3::new(8.0, 6.0, 3.0);
            world.objects.upsert(region, prim(1, Vec3::new(128.0, 128.0, 22.0), big, 0));
            world.objects.upsert(region, prim(2, Vec3::new(178.0, 128.0, 22.0), big, 0));
            let o = outlines(&world, Accents::default(), Vec2::new(128.0, 128.0), 200.0);
            assert_eq!(o.marks.len(), 2);
            // a frame of 100 points around the first one, at the outlines' zoom
            let view = View::new(pos2(400.0, 300.0), (256128.0, 256128.0), 2.0, 0.0);
            let frame = Frame::of(&view, (256000, 256000), o.ppm);
            let rect = Rect::from_center_size(pos2(400.0, 300.0), egui::vec2(100.0, 100.0));
            let mesh = o.mesh(&frame, rect);
            assert_eq!(mesh.vertices.len(), o.marks[0].vertices.len());
            assert!(mesh.indices.iter().all(|i| (*i as usize) < mesh.vertices.len()));
            // its centre is the middle of the frame
            let centre = mesh.vertices.last().unwrap().pos;
            assert!((centre - pos2(400.0, 300.0)).length() < 0.01, "{centre:?}");
            // a wider frame shows both, the second with its own triangles
            let wide = o.mesh(&frame, rect.expand(100.0));
            assert_eq!(wide.vertices.len(), o.kept.mesh().vertices.len());
            assert_eq!(wide.indices, o.kept.mesh().indices);
            // and what the renderer keeps is every prim outlined, in or out
            // of the frame, each index a vertex of it
            let kept = o.kept.mesh();
            assert!(kept.indices.iter().all(|i| (*i as usize) < kept.vertices.len()));
            assert!(
                o.marks
                    .iter()
                    .all(|m| kept.indices[m.indices.clone()].iter().all(|i| m.vertices.contains(&(*i as usize))))
            );
        }
    }
}
