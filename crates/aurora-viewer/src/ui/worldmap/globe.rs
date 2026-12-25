//! The world map's globe. Firestorm has no counterpart (its map stops at
//! its widest flat zoom, LLWorldMapView::adjustZoomSliderBounds); this view
//! is Aurora's own. Shown past the flat map's widest view, or at every zoom
//! with the map's Globe switch (`MapSettings::world_globe`), when it is the
//! whole map: the same tiles, regions, people, items and clicks as the flat
//! map, through `GlobeView` (`projection.rs` draws either).
//!
//! The grid is flat, so it is wrapped as a cap: an azimuthal equidistant
//! projection around a middle (`cap`). Directions and distances from that
//! middle stay true; further out, shapes widen across (by θ / sin θ). Seen
//! whole, the middle is [`GRID_CENTER`], where the mainland keeps its shapes
//! and the far side is ocean. Another grid's land can lie anywhere (an
//! OpenSim grid's often near 10000, 10000): there the middle seen whole is
//! where the map was when the globe opened ([`middle_for`]). A flight to a
//! place past the tiles' reach brings the middle along, and so does a pan
//! fully zoomed in, where the middle is out of sight, so no region is ever
//! out of reach. Turned by hand on the globe (a drag, the wheel), it turns
//! about its middle, as far as most of the far side: a ball, whose land
//! comes back round, not a window sliding over an endless plane, where the
//! land would be left behind and, a whole turn on, wrapped back to the
//! front as a line. Zooming in, the middle slides to the point
//! looked at (`close`, from the zoom), so that up close any region, a far
//! estate too, is drawn true: there the globe is the flat map, north up. At
//! the middle a region is [`RAD_PER_REGION`] of arc, which ties the globe's
//! radius to the flat map's pixels per region and lets one zoom run into the
//! other. Positions are worked in f64: fully zoomed in, the radius is about
//! 2.7 million points.
//!
//! The scale is not a real planet's: with 1024 regions (262 km) to the rim,
//! the globe's radius is about 167 km, a small moon. At the Earth's 6371 km
//! the whole grid would cover under 5° of arc, a flat stamp on a blue ball.
//!
//! Behind it, the real night sky (`sky.rs`); the region's sun lights it.

use super::OCEAN;
use super::sky::Sky;
use egui::epaint::Vertex;
use egui::{Color32, Mesh, Pos2, Rect, Vec2, pos2, vec2};
use glam::{DMat3, DVec2, DVec3, Quat, Vec3};
use std::f64::consts::{FRAC_PI_2, PI};

/// The middle of the cap seen whole on Second Life, in regions: the middle
/// of the 2048-region square the mainland continents sit in.
pub const GRID_CENTER: DVec2 = DVec2::new(1024.0, 1024.0);
/// Radians of arc per region: the square's half side reaches the rim (90°).
const RAD_PER_REGION: f64 = FRAC_PI_2 / 1024.0;
/// Tiles are laid up to this far from the cap's middle; the antipode would
/// pinch them.
const MAX_THETA: f64 = 0.9 * PI;
/// How far (regions) the point looked at may lie from the middle seen whole
/// before the middle follows it: the whole side facing us around it then
/// stays within the tiles' reach (`MAX_THETA`), drawn and unstretched.
const REACH: f64 = (MAX_THETA - FRAC_PI_2) / RAD_PER_REGION;
/// How far (regions) a turn by hand takes the point looked at from the
/// middle: most of the far side, short of the point opposite the middle,
/// where every direction of the grid meets.
const TURN_REACH: f64 = MAX_THETA / RAD_PER_REGION * 0.95;
/// The zooms (log2 of pixels per region / 256, the flat map's) between which
/// the cap's middle slides from the globe's middle seen whole to the point looked at, and
/// the sun's shading fades out: the globe seen whole at the first, a view a
/// few dozen regions across (the flat map's look) at the second.
const CLOSE_FROM: f32 = -8.5;
const CLOSE_TO: f32 = -4.5;
/// The most quads a tile side is cut into (a coarse tile seen whole); a
/// tile small on the globe takes fewer.
const SUBDIV_MAX: usize = 8;
/// The globe at its smallest, as a share of the map's shorter side.
const MIN_RADIUS_SHARE: f32 = 0.3;

/// Behind the globe.
const SPACE: Color32 = Color32::from_rgb(0x07, 0x0B, 0x16);
/// The rim's haze.
const HALO: Color32 = Color32::from_rgb(0x6F, 0xB8, 0xE0);

/// Grid position (regions) -> point on the unit sphere of the cap around
/// `cap`: the cap's middle at +Z, east +X, north +Y.
pub fn to_local(cap: DVec2, g: DVec2) -> DVec3 {
    let d = g - cap;
    let len = d.length();
    if len < 1e-12 {
        return DVec3::Z;
    }
    let theta = len * RAD_PER_REGION;
    let s = theta.sin() / len;
    DVec3::new(d.x * s, d.y * s, theta.cos())
}

/// Point on the cap's sphere -> grid position (regions).
pub fn from_local(cap: DVec2, p: DVec3) -> DVec2 {
    let p = p.normalize_or(DVec3::Z);
    let theta = p.z.clamp(-1.0, 1.0).acos();
    let r = p.truncate().length();
    if r < 1e-15 {
        return cap;
    }
    cap + p.truncate() / r * (theta / RAD_PER_REGION)
}

/// East, north and up of the cap's sphere at a grid position.
fn frame_at(cap: DVec2, g: DVec2) -> (DVec3, DVec3, DVec3) {
    let up = to_local(cap, g);
    let east = to_local(cap, g + DVec2::new(0.5, 0.0)) - to_local(cap, g - DVec2::new(0.5, 0.0));
    let east = (east - up * east.dot(up)).normalize_or(DVec3::X);
    (east, up.cross(east), up)
}

/// 0 seen whole (the globe's own look) .. 1 close in (the flat map's): how
/// far the cap's middle has slid to the point looked at, and the sun's
/// shading faded.
pub fn closeness(zoom: f32) -> f64 {
    let t = ((zoom - CLOSE_FROM) / (CLOSE_TO - CLOSE_FROM)).clamp(0.0, 1.0) as f64;
    t * t * (3.0 - 2.0 * t)
}

/// The smallest zoom of the globe: seen whole, `MIN_RADIUS_SHARE` of the
/// map's shorter side across.
pub fn min_zoom(rect: Rect) -> f32 {
    let radius = rect.width().min(rect.height()) * MIN_RADIUS_SHARE;
    ((radius as f64 * RAD_PER_REGION / 256.0).log2()) as f32
}

/// The region's sun and moon as seen from the globe: their directions in the
/// cap's frame, each also the point of the globe they stand over.
#[derive(Clone, Copy, Debug)]
pub struct Light {
    pub sun: Vec3,
    pub moon: Vec3,
}

impl Light {
    /// The region's sky directions (x east, y north, z up), as they stand
    /// over our grid position `me`: the sun high over us stands over a point
    /// near us, a setting sun over a point a quarter of the globe away.
    pub fn from_region(cap: DVec2, me: DVec2, sun: Vec3, moon: Vec3) -> Light {
        Light {
            sun: sky_to_local(cap, me, sun),
            moon: sky_to_local(cap, me, moon),
        }
    }
}

/// A direction of a region's sky (x east, y north, z up) at a grid position
/// -> the cap's frame, through the globe's east, north and up there.
pub fn sky_to_local(cap: DVec2, g: DVec2, d: Vec3) -> Vec3 {
    let (east, north, up) = frame_at(cap, g);
    let d = d.as_dvec3();
    (east * d.x + north * d.y + up * d.z).normalize_or(up).as_vec3()
}

/// The middle of the globe seen whole: Second Life's mainland square, or on
/// another grid the place the map shows (`focus`), whose land may lie
/// anywhere on the grid.
pub fn middle_for(second_life: bool, focus: DVec2) -> DVec2 {
    if second_life { GRID_CENTER } else { focus }
}

/// The globe's state: its middle seen whole, the point looked at, a turn
/// under way, and whether the map's switch keeps it at every zoom. The zoom
/// is the map's own.
pub struct Globe {
    middle: DVec2,
    focus: DVec2,
    /// A place asked for and the zoom to land at (`turn_to`): the flight
    /// there starts at the next frame, from the view then.
    pending: Option<(DVec2, f32)>,
    flight: Option<Flight>,
    /// On through the map's Globe switch: the globe at every zoom. Off, it
    /// is the flat map's widest view gone on, and zooming back in past that
    /// view brings the flat map back.
    pub pinned: bool,
}

impl Globe {
    /// A globe looking at `focus`, around the middle of its grid
    /// ([`middle_for`]).
    pub fn new(focus: DVec2, second_life: bool, pinned: bool) -> Globe {
        let mut g = Globe {
            middle: middle_for(second_life, focus),
            focus,
            pending: None,
            flight: None,
            pinned,
        };
        g.look_at(focus, true);
        g
    }

    /// Looks at a grid position. With `follow` (a place flown to, the globe
    /// opening, a pan fully zoomed in): past the tiles' reach from the
    /// middle seen whole, the middle comes along, as far behind as that
    /// reach. Else (turned by hand on the globe) the globe turns about its
    /// middle, as far as `TURN_REACH`.
    fn look_at(&mut self, g: DVec2, follow: bool) {
        let d = g - self.middle;
        if follow {
            self.focus = g;
            if d.length() > REACH {
                self.middle = g - d.normalize() * REACH;
            }
        } else {
            self.focus = if d.length() > TURN_REACH {
                self.middle + d.normalize() * TURN_REACH
            } else {
                g
            };
        }
    }

    /// The grid position (regions) at the middle of the view.
    pub fn focus(&self) -> DVec2 {
        self.focus
    }

    /// The view of the globe for this frame.
    pub fn view(&self, rect: Rect, zoom: f32) -> GlobeView {
        GlobeView::new(rect, self.middle, self.focus, zoom)
    }

    /// A drag: the point that was under the pointer stays under it. It
    /// ends a flight.
    pub fn drag(&mut self, view: &GlobeView, delta: Vec2) {
        let middle = view.center_px - delta;
        if let Some(g) = view.to_grid(middle) {
            self.look_at(g, view.is_flat());
            self.cancel_flight();
        }
    }

    /// A zoom around a point of `view`: the grid position `under` keeps its
    /// place on screen as the scale grows `k` times.
    pub fn zoom_about(&mut self, view: &GlobeView, under: DVec2, k: f64) {
        self.look_at(under + (self.focus - under) / k.max(1e-9), view.is_flat());
    }

    /// Fly to a grid position, landing at `zoom`.
    pub fn turn_to(&mut self, g: DVec2, zoom: f32) {
        self.pending = Some((g, zoom));
        self.flight = None;
    }

    /// Where the view is going: a flight's end, else the point looked at.
    pub fn destination(&self) -> DVec2 {
        match (&self.pending, &self.flight) {
            (Some((g, _)), _) => *g,
            (None, Some(f)) => f.to,
            (None, None) => self.focus,
        }
    }

    /// The zoom a flight asked for or under way lands at. The map's own
    /// zoom is the flight's while it lasts, zoomed out on the way.
    pub fn landing_zoom(&self) -> Option<f32> {
        match (&self.pending, &self.flight) {
            (Some((_, zoom)), _) => Some(*zoom),
            (None, Some(f)) => Some(f.to_zoom),
            (None, None) => None,
        }
    }

    /// The wheel, the zoom buttons or a drag take over from a flight.
    pub fn cancel_flight(&mut self) {
        self.pending = None;
        self.flight = None;
    }

    /// One frame of a flight: it starts from `zoom` on a map `view_px`
    /// points wide when one was asked for, moves the point looked at, and
    /// gives the zoom to show while it lasts (the last frame's included).
    pub fn fly(&mut self, dt: f32, zoom: f32, view_px: f32) -> Option<f32> {
        if let Some((to, to_zoom)) = self.pending.take() {
            self.flight = Flight::new(self.focus, zoom, to, to_zoom, view_px as f64);
            if self.flight.is_none() {
                self.look_at(to, true);
            }
        }
        let f = self.flight.as_mut()?;
        f.elapsed = (f.elapsed + dt).min(f.duration);
        let t = (f.elapsed / f.duration) as f64;
        let (at, zoom) = f.at(f.length * t * t * (3.0 - 2.0 * t));
        if f.elapsed >= f.duration {
            self.flight = None;
        }
        self.look_at(at, true);
        Some(zoom)
    }
}

/// A flight between two views (van Wijk and Nuij, "Smooth and efficient
/// zooming and panning", 2003): the view widens as it leaves, crosses at
/// height and narrows as it lands, the path that feels shortest; a long
/// trip rises high, a short hop hardly at all. `ρ` sets how much it rises
/// (the paper's √2). Worked in view widths (regions across the map) and
/// the distance along the straight line on the grid.
struct Flight {
    from: DVec2,
    to: DVec2,
    /// The zoom it lands at.
    to_zoom: f32,
    dir: DVec2,
    view_px: f64,
    w0: f64,
    /// The zoom ratio's direction when there is no distance to cover
    /// (+1 zooming out, -1 in), else 0.
    in_place: f64,
    r0: f64,
    /// The path's length (`S`, in the paper's units).
    length: f64,
    duration: f32,
    elapsed: f32,
}

/// How much a flight rises (the paper's ρ).
const RHO: f64 = std::f64::consts::SQRT_2;
/// Seconds per unit of path length, and the bounds of a flight's duration.
const FLIGHT_PACE: f64 = 0.45;
const FLIGHT_MIN: f32 = 0.5;
const FLIGHT_MAX: f32 = 3.5;

impl Flight {
    /// From `from` at `zoom0` to `to` at `zoom1`; `None` when there is
    /// nothing to fly (already there).
    fn new(from: DVec2, zoom0: f32, to: DVec2, zoom1: f32, view_px: f64) -> Option<Flight> {
        let width = |zoom: f32| view_px / (256.0 * (zoom as f64).exp2());
        let (w0, w1) = (width(zoom0), width(zoom1));
        if !(w0 > 0.0 && w1 > 0.0 && w0.is_finite() && w1.is_finite()) {
            // no view to fly in (a map with no width)
            return None;
        }
        let d = from.distance(to);
        let rho2 = RHO * RHO;
        let (dir, in_place, r0, length) = if d < 1e-6 * w0.min(w1) {
            let ratio = (w1 / w0).ln();
            if ratio.abs() < 1e-6 {
                return None;
            }
            (DVec2::X, ratio.signum(), 0.0, ratio.abs() / RHO)
        } else {
            // b_i and r_i of the paper, r = ln(-b + sqrt(b² + 1)) = -asinh(b)
            let b0 = (w1 * w1 - w0 * w0 + rho2 * rho2 * d * d) / (2.0 * w0 * rho2 * d);
            let b1 = (w1 * w1 - w0 * w0 - rho2 * rho2 * d * d) / (2.0 * w1 * rho2 * d);
            let (r0, r1) = (-b0.asinh(), -b1.asinh());
            ((to - from) / d, 0.0, r0, (r1 - r0) / RHO)
        };
        Some(Flight {
            from,
            to,
            to_zoom: zoom1,
            dir,
            view_px,
            w0,
            in_place,
            r0,
            length,
            duration: ((length * FLIGHT_PACE) as f32).clamp(FLIGHT_MIN, FLIGHT_MAX),
            elapsed: 0.0,
        })
    }

    /// The point looked at and the zoom at path length `s` (0 ..= `length`).
    fn at(&self, s: f64) -> (DVec2, f32) {
        let width = if self.in_place != 0.0 {
            self.w0 * (self.in_place * RHO * s).exp()
        } else {
            self.w0 * self.r0.cosh() / (RHO * s + self.r0).cosh()
        };
        let at = if s >= self.length {
            self.to
        } else if self.in_place != 0.0 {
            self.from
        } else {
            let u = self.w0 / (RHO * RHO) * (self.r0.cosh() * (RHO * s + self.r0).tanh() - self.r0.sinh());
            self.from + self.dir * u
        };
        (at, (self.view_px / width / 256.0).log2() as f32)
    }
}

/// One frame's view of the globe: where it sits on screen, its radius, the
/// cap's middle and the turn that brings the point looked at to the middle,
/// north up.
pub struct GlobeView {
    center_px: Pos2,
    radius: f64,
    cap: DVec2,
    /// Cap frame -> view frame (+Z towards us).
    rot: DMat3,
    close: f64,
    /// The sun in the view's frame, once known (`with_light`).
    sun: Option<Vec3>,
}

impl GlobeView {
    pub fn new(rect: Rect, middle: DVec2, focus: DVec2, zoom: f32) -> GlobeView {
        let close = closeness(zoom);
        let cap = middle.lerp(focus, close);
        let (east, north, up) = frame_at(cap, focus);
        GlobeView {
            center_px: rect.center(),
            radius: 256.0 * (zoom as f64).exp2() / RAD_PER_REGION,
            cap,
            rot: DMat3::from_cols(east, north, up).transpose(),
            close,
            sun: None,
        }
    }

    pub fn cap(&self) -> DVec2 {
        self.cap
    }

    /// Fully zoomed in, where the cap's middle is the point looked at: the
    /// flat map's view, panned over the grid like it, the middle seen whole
    /// out of sight.
    fn is_flat(&self) -> bool {
        self.close >= 1.0
    }

    /// Whether a grid position is within the tiles' reach of the cap's
    /// middle. Further, `to_local` is no place: past the antipode it wraps
    /// the plane round again, a whole turn on back to the front.
    fn on_cap(&self, g: DVec2) -> bool {
        g.distance(self.cap) * RAD_PER_REGION <= MAX_THETA
    }

    #[cfg(test)]
    pub fn radius(&self) -> f64 {
        self.radius
    }

    /// Light the globe by the region's sun (`light`, cap frame).
    pub fn with_light(mut self, light: Option<&Light>) -> GlobeView {
        self.sun = light.map(|l| (self.rot.as_mat3() * l.sun).normalize_or(Vec3::Z));
        self
    }

    /// Cap frame -> view frame, for the sky.
    pub fn rotation(&self) -> Quat {
        Quat::from_mat3(&self.rot.as_mat3())
    }

    /// The view-frame point of a grid position.
    fn view_point(&self, g: DVec2) -> DVec3 {
        self.rot * to_local(self.cap, g)
    }

    fn screen_of(&self, v: DVec3) -> Pos2 {
        pos2(
            (self.center_px.x as f64 + v.x * self.radius) as f32,
            (self.center_px.y as f64 - v.y * self.radius) as f32,
        )
    }

    /// Screen point of a grid position, and how much it faces us (> 0: on
    /// the near side).
    pub fn project(&self, g: DVec2) -> (Pos2, f32) {
        let v = self.view_point(g);
        (self.screen_of(v), v.z as f32)
    }

    /// Screen point of a grid position on the near side, within the tiles'
    /// reach.
    pub fn to_screen(&self, g: DVec2) -> Option<Pos2> {
        let (p, z) = self.project(g);
        (z > 0.0 && self.on_cap(g)).then_some(p)
    }

    /// Grid position under a screen point drawn as a place: on the globe and
    /// within the tiles' reach. Around the point opposite the cap's middle
    /// the globe is plain ocean, and nothing there is hovered or clicked.
    pub fn to_place(&self, at: Pos2) -> Option<DVec2> {
        self.to_grid(at).filter(|&g| self.on_cap(g))
    }

    /// Grid position under a screen point, if it is on the globe.
    pub fn to_grid(&self, at: Pos2) -> Option<DVec2> {
        let x = (at.x as f64 - self.center_px.x as f64) / self.radius;
        let y = (self.center_px.y as f64 - at.y as f64) / self.radius;
        let r2 = x * x + y * y;
        if r2 > 1.0 {
            return None;
        }
        let v = DVec3::new(x, y, (1.0 - r2).sqrt());
        Some(from_local(self.cap, self.rot.transpose() * v))
    }

    /// Points per metre across the screen at `at`, measured on the grid
    /// under a short step either side: the flat map's `zoom.exp2()` holds
    /// only where the cap's middle faces us, and the turned globe shows the
    /// grid squeezed across. None off the globe.
    pub fn points_per_metre_across(&self, at: Pos2) -> Option<f32> {
        const STEP: f32 = 4.0;
        let a = self.to_grid(at - vec2(STEP, 0.0))?;
        let b = self.to_grid(at + vec2(STEP, 0.0))?;
        let metres = a.distance(b) * 256.0;
        (metres > 1e-9).then(|| (2.0 * f64::from(STEP) / metres) as f32)
    }

    /// Whether the globe covers the whole of `rect` (no space to draw).
    fn covers(&self, rect: Rect) -> bool {
        let c = self.center_px;
        [rect.left_top(), rect.right_top(), rect.left_bottom(), rect.right_bottom()]
            .iter()
            .all(|p| ((p.x - c.x) as f64).hypot((p.y - c.y) as f64) < self.radius * 0.999)
    }

    /// The grid box (regions) of what shows of the globe in `rect`: the
    /// points under a lattice over it and, when the rim is in view, the
    /// whole near side.
    pub fn visible_bounds(&self, rect: Rect) -> Option<(DVec2, DVec2)> {
        const N: usize = 16;
        let mut lo = DVec2::splat(f64::MAX);
        let mut hi = DVec2::splat(f64::MIN);
        let mut add = |g: DVec2| {
            lo = lo.min(g);
            hi = hi.max(g);
        };
        let mut rim = false;
        for j in 0..=N {
            for i in 0..=N {
                let at = rect.min + vec2(rect.width() * i as f32 / N as f32, rect.height() * j as f32 / N as f32);
                match self.to_grid(at) {
                    Some(g) => add(g),
                    None => rim = true,
                }
            }
        }
        if rim {
            for s in 0..64 {
                let a = s as f64 / 64.0 * std::f64::consts::TAU;
                let v = DVec3::new(a.cos() * 0.999, a.sin() * 0.999, (1.0 - 0.999f64 * 0.999).sqrt());
                add(from_local(self.cap, self.rot.transpose() * v));
            }
            add(self.to_grid(self.center_px)?);
        }
        (lo.x <= hi.x).then_some((lo.max(DVec2::ZERO), hi))
    }

    /// The light on a view-frame point: the sun's day and night, faded to
    /// the flat map's plain light as the view closes in.
    fn light_at(&self, v: Vec3) -> Vec3 {
        lit(v, self.sun).lerp(Vec3::ONE, self.close as f32)
    }

    /// Space, the sky, the rim's haze and the ocean, under the tiles. Close
    /// in, where the globe fills the map and the light has faded, the
    /// flat map's plain ocean.
    pub fn paint_backdrop(&self, painter: &egui::Painter, rect: Rect, sky: &mut Sky, light: Option<&Light>) {
        if self.covers(rect) && self.close >= 0.999 {
            painter.rect_filled(rect, 0.0, OCEAN);
            return;
        }
        let c = self.center_px;
        let r = self.radius as f32;
        if !self.covers(rect) {
            painter.rect_filled(rect, 0.0, SPACE);
            sky.paint(painter, rect, &self.rotation(), light);
            painter.add(halo(c, r, self.sun));
        }
        painter.add(ocean_disc(c, r, |v| self.light_at(v)));
    }

    /// Whether any of a map tile (grid regions `x0`, `y0`, `t` a side) may
    /// show: within the tiles' reach and not wholly behind the rim. Asked
    /// before the tile is loaded, so the far side is never downloaded.
    pub fn tile_shows(&self, x0: f64, y0: f64, t: f64) -> bool {
        let mid = DVec2::new(x0 + t * 0.5, y0 + t * 0.5);
        self.on_cap(mid) && self.view_point(mid).z >= -0.3
    }

    /// One map tile (grid regions `x0`, `y0`, `t` a side), as a patch of the
    /// globe cut finer the larger its arc; nothing when behind the rim.
    pub fn paint_tile(&self, painter: &egui::Painter, tex: egui::TextureId, x0: f64, y0: f64, t: f64) {
        if !self.tile_shows(x0, y0, t) {
            return;
        }
        let subdiv = ((t * RAD_PER_REGION / 0.025).ceil() as usize).clamp(1, SUBDIV_MAX);
        if let Some(mesh) = tile_mesh(self, tex, x0, y0, t, subdiv) {
            painter.add(mesh);
        }
    }
}

/// Lambert light from the viewer: the rim darkens, as on a lit ball.
fn light(z: f32) -> f32 {
    0.35 + 0.65 * z.max(0.0).powf(0.6)
}

/// The night side's light: dim and a little blue, so that the land still
/// reads.
const NIGHT: Vec3 = Vec3::new(0.3, 0.34, 0.5);

/// The light on a point of the globe (`v`, unit, in the view's frame): from
/// the viewer when the sun is unknown; else the sun's (`sun`, view frame)
/// falling off towards a soft terminator, the night side dim, and a little
/// of the viewer's limb darkening kept so the ball stays round.
fn lit(v: Vec3, sun: Option<Vec3>) -> Vec3 {
    let limb = light(v.z);
    match sun {
        None => Vec3::splat(limb),
        Some(s) => {
            let d = v.dot(s);
            let t = ((d + 0.12) / 0.3).clamp(0.0, 1.0);
            let day = t * t * (3.0 - 2.0 * t);
            NIGHT.lerp(Vec3::splat(0.6 + 0.4 * d.max(0.0)), day) * (0.65 + 0.35 * limb)
        }
    }
}

fn shade(c: Color32, f: Vec3) -> Color32 {
    let m = |v: u8, f: f32| (v as f32 * f).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(m(c.r(), f.x), m(c.g(), f.y), m(c.b(), f.z))
}

/// One tile as a curved patch; triangles behind the rim are left out, and a
/// tile left with none is `None`: egui-wgpu panics on a mesh whose vertices
/// come with no index ("buffer slice can not be empty"), which took the
/// render thread down on the grid, where tiles sit at the rim.
fn tile_mesh(view: &GlobeView, tex: egui::TextureId, x0: f64, y0: f64, t: f64, subdiv: usize) -> Option<Mesh> {
    let mut mesh = Mesh::with_texture(tex);
    let n = subdiv + 1;
    let mut z = Vec::with_capacity(n * n);
    for j in 0..n {
        for i in 0..n {
            let (u, w) = (i as f64 / subdiv as f64, j as f64 / subdiv as f64);
            let v = view.view_point(DVec2::new(x0 + t * u, y0 + t * w));
            z.push(v.z);
            mesh.vertices.push(Vertex {
                pos: view.screen_of(v),
                // the tile's image is north up: its top row is the far edge
                uv: pos2(u as f32, 1.0 - w as f32),
                color: shade(Color32::WHITE, view.light_at(v.as_vec3())),
            });
        }
    }
    for j in 0..subdiv {
        for i in 0..subdiv {
            let a = j * n + i;
            let quad = [a, a + 1, a + n, a + n + 1];
            if quad.iter().all(|&k| z[k] > -0.02) {
                let [a, b, cc, d] = quad.map(|k| k as u32);
                mesh.add_triangle(a, b, d);
                mesh.add_triangle(a, d, cc);
            }
        }
    }
    (!mesh.indices.is_empty()).then_some(mesh)
}

/// The ocean: a disc in rings, closer together at the rim, lit as the land.
/// Fine enough everywhere that the terminator, interpolated across its
/// triangles, stays a smooth curve.
fn ocean_disc(c: Pos2, r: f32, light: impl Fn(Vec3) -> Vec3) -> Mesh {
    const RINGS: usize = 40;
    const SEGS: usize = 160;
    let mut mesh = Mesh::default();
    mesh.colored_vertex(c, shade(OCEAN, light(Vec3::Z)));
    for k in 1..=RINGS {
        // rings closer together at the rim, where the light changes fastest
        let a = k as f32 / RINGS as f32 * std::f32::consts::FRAC_PI_2;
        let (rr, z) = (a.sin(), a.cos());
        for s in 0..SEGS {
            let phi = s as f32 / SEGS as f32 * std::f32::consts::TAU;
            let v = Vec3::new(phi.cos() * rr, -phi.sin() * rr, z);
            mesh.colored_vertex(c + vec2(phi.cos(), phi.sin()) * rr * r, shade(OCEAN, light(v)));
        }
    }
    let ring = |k: usize, s: usize| (1 + (k - 1) * SEGS + s % SEGS) as u32;
    for s in 0..SEGS {
        mesh.add_triangle(0, ring(1, s), ring(1, s + 1));
    }
    for k in 1..RINGS {
        for s in 0..SEGS {
            mesh.add_triangle(ring(k, s), ring(k + 1, s), ring(k + 1, s + 1));
            mesh.add_triangle(ring(k, s), ring(k + 1, s + 1), ring(k, s + 1));
        }
    }
    mesh
}

/// A soft haze just outside the rim, lit as the ground under it: bright on
/// the day side, almost gone on the night side; with the sun behind the
/// globe, a thin bright edge towards it (the light scattered forward
/// through the air, as round a backlit planet).
fn halo(c: Pos2, r: f32, sun: Option<Vec3>) -> Mesh {
    const SEGS: usize = 128;
    let width = (r * 0.06).clamp(4.0, 28.0);
    let mut mesh = Mesh::default();
    for s in 0..SEGS {
        let phi = s as f32 / SEGS as f32 * std::f32::consts::TAU;
        let d = vec2(phi.cos(), phi.sin());
        let glow = match sun {
            None => 0.45,
            Some(sun) => halo_glow(Vec3::new(d.x, -d.y, 0.0), sun),
        };
        mesh.colored_vertex(c + d * (r - 1.0), HALO.linear_multiply(glow.min(1.0)));
        mesh.colored_vertex(c + d * (r + width), Color32::TRANSPARENT);
    }
    for s in 0..SEGS {
        let (a, b) = ((2 * s) as u32, (2 * ((s + 1) % SEGS)) as u32);
        mesh.add_triangle(a, a + 1, b + 1);
        mesh.add_triangle(a, b + 1, b);
    }
    mesh
}

/// The haze's strength at a point of the rim (`rim`, view frame, z = 0)
/// under the sun (`sun`, view frame).
fn halo_glow(rim: Vec3, sun: Vec3) -> f32 {
    let ndl = rim.dot(sun);
    let t = ((ndl + 0.1) / 0.35).clamp(0.0, 1.0);
    let day = t * t * (3.0 - 2.0 * t);
    // forward scattering: the sun behind the globe and near this side
    let behind = (-sun.z).max(0.0);
    let toward = ndl.max(0.0) / (1.0 - sun.z * sun.z).sqrt().max(1e-3);
    let scatter = behind * behind * toward.min(1.0).powi(6);
    (0.03 + 0.55 * day + 0.6 * scatter).min(1.0)
}

/// AURORA_DEMO_MAP=…,globe: made-up coarse tiles around the demo regions
/// (the offline demo has no map server), so the globe shows land and its
/// laying of the tiles can be checked by eye. Land is a sum of blobs over
/// grid positions, so neighbouring tiles join without seams; a long
/// peninsula points north to show which way is up.
pub fn demo_tiles() -> Vec<((u32, u32), egui::ColorImage)> {
    const PX: usize = 256;
    let blobs: [(f64, f64, f64); 6] = [
        (1000.0, 1000.0, 110.0),
        (1090.0, 1150.0, 70.0),
        (1240.0, 1040.0, 85.0),
        (900.0, 1170.0, 55.0),
        (1010.0, 1240.0, 30.0),
        (1010.0, 1320.0, 24.0),
    ];
    let land = |gx: f64, gy: f64| {
        let f: f64 = blobs
            .iter()
            .map(|&(bx, by, br)| (-((gx - bx).powi(2) + (gy - by).powi(2)) / (br * br)).exp())
            .sum();
        f + 0.12 * (gx * 0.09).sin() * (gy * 0.07).cos()
    };
    // the map server's water is the ocean's blue
    let water = [OCEAN.r(), OCEAN.g(), OCEAN.b()];
    let mut out = Vec::new();
    const TILE: u32 = 1 << (crate::ui::map_tiles::MAP_LEVELS - 1);
    let t = TILE as f64;
    for ty in 6..12u32 {
        for tx in 6..11u32 {
            let (x0, y0) = (tx * TILE, ty * TILE);
            let mut rgb = Vec::with_capacity(PX * PX * 3);
            for py in 0..PX {
                let gy = y0 as f64 + t - (py as f64 + 0.5) / PX as f64 * t;
                for px in 0..PX {
                    let gx = x0 as f64 + (px as f64 + 0.5) / PX as f64 * t;
                    let f = land(gx, gy);
                    let c = if f > 0.45 {
                        let h = ((f - 0.45) * 1.6).min(1.0);
                        let lerp = |a: f64, b: f64| (a + (b - a) * h) as u8;
                        [lerp(94.0, 176.0), lerp(140.0, 160.0), lerp(74.0, 110.0)]
                    } else {
                        water
                    };
                    rgb.extend_from_slice(&c);
                }
            }
            out.push(((x0, y0), egui::ColorImage::from_rgb([PX, PX], &rgb)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect() -> Rect {
        Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 600.0))
    }

    /// The scale across the middle of the view (the world map's scale bar):
    /// the flat map's where the cap's middle faces us, smaller where the
    /// globe has turned away from it, and none off the globe.
    #[test]
    fn the_scale_across_follows_the_turned_globe() {
        let zoom = -9.0f32;
        let v = GlobeView::new(rect(), GRID_CENTER, GRID_CENTER, zoom);
        let facing = v.points_per_metre_across(rect().center()).expect("on the globe");
        assert!((facing / zoom.exp2() - 1.0).abs() < 0.01, "{facing}");
        let turned = GlobeView::new(rect(), GRID_CENTER, GRID_CENTER + DVec2::new(0.0, 800.0), zoom);
        let away = turned.points_per_metre_across(rect().center()).expect("on the globe");
        assert!(away < facing * 0.95, "{away} against {facing}");
        assert!(v.points_per_metre_across(pos2(-5000.0, -5000.0)).is_none());
    }

    /// The zoom at which a region measures `ppr` points.
    fn zoom_for(ppr: f64) -> f32 {
        (ppr / 256.0).log2() as f32
    }

    #[test]
    fn grid_positions_round_trip_through_the_sphere() {
        // up to the farthest tiles laid (MAX_THETA); 2048 regions out is
        // the antipode, where the cap wraps
        for cap in [GRID_CENTER, DVec2::new(1800.0, 2300.0)] {
            for g in [
                (1024.0, 1024.0),
                (1000.0, 1000.0),
                (1300.0, 900.0),
                (200.0, 1800.0),
                (2200.0, 2000.0),
            ] {
                let g = DVec2::from(g);
                let back = from_local(cap, to_local(cap, g));
                assert!(back.distance(g) < 1e-6, "{g} came back as {back}");
            }
        }
    }

    #[test]
    fn east_is_right_and_north_is_up_at_the_middle_at_every_zoom() {
        // seen whole, a spot far from the cap's middle has its grid sheared
        // by the wrap (north leans): only close in, where the cap has slid
        // to it, is it straight
        for (focus, ppr) in [((1000.0, 1000.0), 0.4), ((1600.0, 2200.0), 16.0), ((1600.0, 2200.0), 4096.0)] {
            let f = DVec2::from(focus);
            let v = GlobeView::new(rect(), GRID_CENTER, f, zoom_for(ppr));
            let (mid, z) = v.project(f);
            assert!(z > 0.999 && mid.distance(rect().center()) < 0.01, "{focus:?} at {ppr}");
            let step = 2.0 / ppr;
            let east = v.to_screen(f + DVec2::new(step, 0.0)).unwrap();
            let north = v.to_screen(f + DVec2::new(0.0, step)).unwrap();
            assert!(east.x > mid.x && (east.y - mid.y).abs() < 0.05, "{focus:?} at {ppr}: east {east:?}");
            assert!(
                north.y < mid.y && (north.x - mid.x).abs() < 0.05,
                "{focus:?} at {ppr}: north {north:?}"
            );
        }
    }

    #[test]
    fn a_region_at_the_middle_measures_the_flat_maps_scale() {
        for ppr in [1.5, 64.0, 4096.0] {
            let f = DVec2::new(1024.0, 1024.0);
            let v = GlobeView::new(rect(), GRID_CENTER, f, zoom_for(ppr));
            let a = v.to_screen(f).unwrap();
            let b = v.to_screen(f + DVec2::new(0.25, 0.0)).unwrap();
            assert!(((b.x - a.x) as f64 / 0.25 - ppr).abs() < ppr * 1e-3, "{ppr}");
        }
    }

    #[test]
    fn close_in_a_far_estate_is_drawn_true() {
        // 1500 regions from the grid's middle, a region seen whole close in
        let f = DVec2::new(1800.0, 2400.0);
        let ppr = 256.0;
        let v = GlobeView::new(rect(), GRID_CENTER, f, zoom_for(ppr));
        let sw = v.to_screen(f).unwrap();
        let ne = v.to_screen(f + DVec2::new(1.0, 1.0)).unwrap();
        let (w, h) = ((ne.x - sw.x) as f64, (sw.y - ne.y) as f64);
        assert!((w - ppr).abs() < 0.5 && (h - ppr).abs() < 0.5, "{w} x {h}");
    }

    #[test]
    fn a_click_finds_the_grid_position_drawn_there_and_stays_steady_up_close() {
        for (focus, ppr) in [((1100.0, 950.0), 0.5), ((1100.0, 950.0), 4096.0)] {
            let f = DVec2::from(focus);
            let v = GlobeView::new(rect(), GRID_CENTER, f, zoom_for(ppr));
            let span = 200.0 / ppr;
            for d in [(0.0, 0.0), (span, 0.3 * span), (-0.7 * span, -span)] {
                let g = f + DVec2::from(d);
                let at = v.to_screen(g).expect("near side");
                let back = v.to_grid(at).expect("on the globe");
                // within a hundredth of a pixel
                assert!(back.distance(g) * ppr < 0.01 + 1e-3 * ppr * span, "{g} picked as {back} at {ppr}");
            }
        }
        let v = GlobeView::new(rect(), GRID_CENTER, GRID_CENTER, min_zoom(rect()));
        assert!(v.to_grid(rect().center() + vec2(v.radius() as f32 + 1.0, 0.0)).is_none());
    }

    #[test]
    fn the_cap_slides_to_the_point_looked_at_as_the_view_closes_in() {
        let f = DVec2::new(1500.0, 700.0);
        assert_eq!(GlobeView::new(rect(), GRID_CENTER, f, CLOSE_FROM - 1.0).cap(), GRID_CENTER);
        assert!(GlobeView::new(rect(), GRID_CENTER, f, CLOSE_TO + 1.0).cap().distance(f) < 1e-9);
        let mid = GlobeView::new(rect(), GRID_CENTER, f, (CLOSE_FROM + CLOSE_TO) * 0.5).cap();
        assert!(mid.distance(GRID_CENTER) > 1.0 && mid.distance(f) > 1.0);
    }

    #[test]
    fn a_drag_keeps_the_point_under_the_pointer() {
        for ppr in [0.5, 16.0, 1024.0] {
            let mut g = Globe::new(DVec2::new(1050.0, 1000.0), true, true);
            let zoom = zoom_for(ppr);
            let v = g.view(rect(), zoom);
            let at = rect().center() + vec2(60.0, -40.0);
            let under = v.to_grid(at).unwrap();
            g.drag(&v, vec2(25.0, 15.0));
            let after = g.view(rect(), zoom).to_screen(under).unwrap();
            // seen whole, keeping north up turns the globe a little too
            let tolerance = if ppr < 1.0 { 1.5 } else { 0.1 };
            assert!(after.distance(at + vec2(25.0, 15.0)) < tolerance, "{ppr}: {after:?}");
        }
    }

    #[test]
    fn a_tile_behind_the_rim_gives_no_mesh_and_a_facing_one_does() {
        let tex = egui::TextureId::Managed(1);
        let zoom = zoom_for(0.5);
        // facing the tile at (1024, 1024): drawn whole
        let front = GlobeView::new(rect(), GRID_CENTER, DVec2::new(1088.0, 1088.0), zoom);
        let mesh = tile_mesh(&front, tex, 1024.0, 1024.0, 128.0, 8).expect("a facing tile is drawn");
        assert_eq!(mesh.indices.len(), 8 * 8 * 6);
        // looking 1180 regions away (about 104°): the tile is past the rim,
        // every triangle left out, and no empty mesh reaches egui
        let away = GlobeView::new(rect(), GRID_CENTER, DVec2::new(1088.0 + 1180.0, 1088.0), zoom);
        assert!(tile_mesh(&away, tex, 1024.0, 1024.0, 128.0, 8).is_none());
        // across the rim (90°): only the near part
        let rim = GlobeView::new(rect(), GRID_CENTER, DVec2::new(1088.0 + 1024.0, 1088.0), zoom);
        let part = tile_mesh(&rim, tex, 1024.0, 1024.0, 128.0, 8).map_or(0, |m| m.indices.len());
        assert!(part < 8 * 8 * 6);
    }

    #[test]
    fn the_whole_globe_is_in_the_bounds_when_its_rim_shows() {
        let v = GlobeView::new(rect(), GRID_CENTER, GRID_CENTER, min_zoom(rect()));
        let (lo, hi) = v.visible_bounds(rect()).unwrap();
        assert!(lo.x < 100.0 && hi.x > 1900.0 && hi.y > 1900.0, "{lo} {hi}");
        // close in: a small box around the middle
        let f = DVec2::new(1000.0, 1000.0);
        let (lo, hi) = GlobeView::new(rect(), GRID_CENTER, f, zoom_for(64.0))
            .visible_bounds(rect())
            .unwrap();
        assert!(lo.x > 990.0 && hi.x < 1010.0 && lo.y > 994.0 && hi.y < 1006.0, "{lo} {hi}");
    }

    #[test]
    fn the_sun_overhead_stands_over_us_and_a_setting_sun_a_quarter_away() {
        let me = DVec2::new(1100.0, 980.0);
        let up = to_local(GRID_CENTER, me).as_vec3();
        assert!(sky_to_local(GRID_CENTER, me, Vec3::Z).distance(up) < 1e-4);
        // setting in the west: 90° from us, towards lower grid x
        let west = sky_to_local(GRID_CENTER, me, Vec3::NEG_X);
        assert!(west.dot(up).abs() < 1e-3);
        let w = from_local(GRID_CENTER, (up + west * 0.01).normalize().as_dvec3());
        assert!(w.x < me.x);
        // north is towards higher grid y
        let north = sky_to_local(GRID_CENTER, me, Vec3::Y);
        let n = from_local(GRID_CENTER, (up + north * 0.01).normalize().as_dvec3());
        assert!(n.y > me.y);
    }

    #[test]
    fn the_day_side_faces_the_sun_and_the_night_side_stays_visible() {
        let sun = Some(Vec3::Z);
        let noon = lit(Vec3::Z, sun);
        let night = lit(Vec3::Z, Some(-Vec3::Z));
        assert!(noon.x > 0.95 && noon.y > 0.95);
        assert!(night.length() < 0.5 * noon.length() && night.z > night.x, "dim and bluish: {night}");
        assert!(night.min_element() > 0.1, "the land still reads at night");
        // no sun known: the viewer's light, as before
        assert_eq!(lit(Vec3::Z, None), Vec3::splat(light(1.0)));
        // close in, the flat map's plain light whatever the hour
        let close = GlobeView::new(rect(), GRID_CENTER, GRID_CENTER, CLOSE_TO + 1.0).with_light(Some(&Light {
            sun: -Vec3::Z,
            moon: Vec3::Z,
        }));
        assert_eq!(close.light_at(Vec3::Z), Vec3::ONE);
    }

    #[test]
    fn the_air_is_dark_on_the_night_side_and_glows_towards_a_sun_behind() {
        let left = Vec3::NEG_X;
        let right = Vec3::X;
        // the sun to the right, beside the globe: the left rim is night
        let beside = Vec3::X;
        assert!(halo_glow(right, beside) > 0.5);
        assert!(halo_glow(left, beside) < 0.06, "night rim {}", halo_glow(left, beside));
        // the sun behind the globe, a little to the right: a bright edge on
        // the right, the rest dark
        let behind = Vec3::new(0.3, 0.0, -0.95).normalize();
        assert!(halo_glow(right, behind) > 0.6);
        assert!(halo_glow(left, behind) < 0.06);
        assert!(halo_glow(Vec3::Y, behind) < 0.2);
    }

    #[test]
    fn a_flight_lands_on_the_place_at_the_zoom_it_left_from() {
        let mut g = Globe::new(GRID_CENTER, true, true);
        let to = DVec2::new(1400.0, 800.0);
        let zoom = zoom_for(64.0);
        g.turn_to(to, zoom);
        let mut last = zoom;
        let mut lowest = zoom;
        for _ in 0..1000 {
            match g.fly(1.0 / 60.0, last, 1000.0) {
                Some(z) => {
                    lowest = lowest.min(z);
                    last = z;
                }
                None => break,
            }
        }
        assert!(g.focus().distance(to) < 1e-9);
        assert!((last - zoom).abs() < 1e-3, "landed at {last}, left at {zoom}");
        // 460 regions away from a view 16 regions across: it rose to see
        // the whole trip
        assert!(lowest < zoom - 4.0, "rose only to {lowest}");
        assert!(g.fly(1.0 / 60.0, last, 1000.0).is_none(), "the flight has ended");
        // a search from the globe seen whole lands at the zoom it asks for
        let whole = min_zoom(rect());
        g.turn_to(GRID_CENTER, -1.0);
        let mut z = whole;
        while let Some(next) = g.fly(1.0 / 60.0, z, rect().width()) {
            z = next;
        }
        assert!(g.focus().distance(GRID_CENTER) < 1e-9);
        assert!((z + 1.0).abs() < 1e-3, "landed at {z}");
    }

    #[test]
    fn a_short_hop_hardly_rises_and_a_long_trip_rises_high() {
        let rise = |d: f64| {
            let f = Flight::new(
                GRID_CENTER,
                zoom_for(64.0),
                GRID_CENTER + DVec2::new(d, 0.0),
                zoom_for(64.0),
                1000.0,
            )
            .unwrap();
            (0..=100).map(|i| f.at(f.length * i as f64 / 100.0).1).fold(f32::MAX, f32::min)
        };
        let start = zoom_for(64.0);
        assert!(start - rise(2.0) < 0.5, "a hop of an eighth of the view");
        assert!(start - rise(1000.0) > 5.0, "a trip across the grid");
        // ends exact, in between it goes the straight way
        let f = Flight::new(GRID_CENTER, zoom_for(4.0), DVec2::new(1300.0, 1024.0), zoom_for(64.0), 1000.0).unwrap();
        let (a, za) = f.at(0.0);
        let (b, zb) = f.at(f.length);
        assert!(a.distance(GRID_CENTER) < 1e-9 && (za - zoom_for(4.0)).abs() < 1e-4);
        assert!(b.distance(DVec2::new(1300.0, 1024.0)) < 1e-6 && (zb - zoom_for(64.0)).abs() < 1e-4);
        let (m, _) = f.at(f.length * 0.5);
        assert!(m.x > 1024.0 && m.x < 1300.0 && (m.y - 1024.0).abs() < 1e-9);
    }

    #[test]
    fn a_grid_far_from_the_mainland_square_is_seen_whole_and_reached() {
        // an OpenSim grid's land near 10000, 10000: the globe opens around it
        let here = DVec2::new(10000.5, 10000.5);
        let mut g = Globe::new(here, false, true);
        let whole = min_zoom(rect());
        let v = g.view(rect(), whole);
        assert_eq!(v.cap(), here);
        let at = v.to_screen(here).expect("faces us");
        assert!(at.distance(rect().center()) < 1e-3);
        // a place 8000 regions away: the flight lands on it, the middle
        // following, and it is drawn true up close
        let far = DVec2::new(2000.5, 10000.5);
        let zoom = zoom_for(64.0);
        g.turn_to(far, zoom);
        let mut z = zoom;
        while let Some(next) = g.fly(1.0 / 60.0, z, 1000.0) {
            z = next;
        }
        assert!(g.focus().distance(far) < 1e-6);
        assert!(g.middle.distance(far) <= REACH + 1e-6);
        let v = g.view(rect(), zoom);
        assert!(v.to_screen(far).expect("faces us").distance(rect().center()) < 1e-3);
        // seen whole from there, the place faces us, and so does the land
        // just short of the rim beyond it, within the tiles' reach
        let v = g.view(rect(), whole);
        assert!(v.to_screen(far).is_some());
        let beyond = far + (far - g.middle).normalize() * 1000.0;
        assert!(v.tile_shows(beyond.x - 0.5, beyond.y - 0.5, 1.0));
        // Second Life keeps the mainland square whatever the place
        assert_eq!(middle_for(true, here), GRID_CENTER);
    }

    #[test]
    fn a_tile_on_the_far_side_is_not_asked_for() {
        let v = GlobeView::new(rect(), GRID_CENTER, GRID_CENTER, min_zoom(rect()));
        assert!(v.tile_shows(1024.0, 1024.0, 128.0));
        assert!(v.tile_shows(1024.0 + 900.0, 1024.0, 128.0), "near the rim");
        assert!(!v.tile_shows(1024.0 + 1500.0, 1024.0, 128.0), "behind the rim");
        assert!(!v.tile_shows(1024.0 + 2000.0, 1024.0, 128.0), "past the tiles' reach");
    }

    #[test]
    fn a_flight_knows_the_zoom_it_lands_at_until_it_ends() {
        let zoom = zoom_for(64.0);
        let mut g = Globe::new(GRID_CENTER, true, true);
        assert_eq!(g.landing_zoom(), None);
        // asked for, then under way
        g.turn_to(DVec2::new(1400.0, 800.0), zoom);
        assert_eq!(g.landing_zoom(), Some(zoom));
        let risen = g.fly(1.0, zoom, 1000.0).expect("under way");
        assert!(risen < zoom - 1.0, "at {risen}");
        assert_eq!(g.landing_zoom(), Some(zoom));
        // another place asked for meanwhile
        g.turn_to(GRID_CENTER, -1.0);
        assert_eq!(g.landing_zoom(), Some(-1.0));
        g.cancel_flight();
        assert_eq!(g.landing_zoom(), None);
        // landed
        g.turn_to(DVec2::new(1400.0, 800.0), zoom);
        while g.fly(0.1, zoom, 1000.0).is_some() {}
        assert_eq!(g.landing_zoom(), None);
    }

    #[test]
    fn a_drag_ends_a_flight() {
        let mut g = Globe::new(GRID_CENTER, true, true);
        g.turn_to(DVec2::new(1400.0, 800.0), zoom_for(64.0));
        assert!(g.fly(0.1, zoom_for(64.0), 1000.0).is_some());
        let v = g.view(rect(), zoom_for(64.0));
        g.drag(&v, vec2(10.0, 0.0));
        assert!(g.fly(0.1, zoom_for(64.0), 1000.0).is_none());
    }

    #[test]
    fn spinning_the_globe_by_hand_keeps_the_land_on_it() {
        // dragged on and on across the far side, the globe turns about its
        // middle and stops short of the point opposite it; dragged back,
        // the mainland faces us again, tiles and all
        let whole = min_zoom(rect());
        for second_life in [true, false] {
            let mut g = Globe::new(GRID_CENTER, second_life, true);
            for _ in 0..400 {
                let v = g.view(rect(), whole);
                g.drag(&v, vec2(-40.0, 0.0));
            }
            assert_eq!(g.middle, GRID_CENTER, "{second_life}");
            let far = g.focus().distance(GRID_CENTER);
            assert!(far > 0.9 * TURN_REACH && far <= TURN_REACH + 1e-6, "{second_life}: {far}");
            // a few dozen drags back, the mainland faces us, tiles and all
            let mut back = false;
            for _ in 0..60 {
                let v = g.view(rect(), whole);
                if v.to_screen(GRID_CENTER).is_some() && v.tile_shows(GRID_CENTER.x - 64.0, GRID_CENTER.y - 64.0, 128.0) {
                    back = true;
                    break;
                }
                g.drag(&v, vec2(40.0, 0.0));
            }
            assert!(back, "{second_life}: {:?}", g.focus());
            // around the point opposite the middle, plain ocean: nothing
            // there is hovered or clicked
            let v = GlobeView::new(rect(), GRID_CENTER, g.middle + DVec2::new(TURN_REACH, 0.0), whole);
            let opposite = v.project(GRID_CENTER + DVec2::new(2048.0, 0.0)).0;
            assert!(v.to_grid(opposite).is_some());
            assert!(v.to_place(opposite).is_none());
        }
    }

    #[test]
    fn land_a_whole_turn_away_is_not_drawn_as_a_line() {
        // the cap's sphere wraps the plane: 4096 regions on, the mainland
        // comes back to the front, squeezed to a line; it is no place, so
        // nothing of it is drawn
        let here = GRID_CENTER + DVec2::new(4096.0, 0.0);
        assert!(to_local(here, GRID_CENTER).z > 0.99);
        for zoom in [min_zoom(rect()), zoom_for(64.0)] {
            let v = GlobeView::new(rect(), here, here, zoom);
            assert!(v.to_screen(GRID_CENTER).is_none());
            assert!(v.to_screen(GRID_CENTER + DVec2::new(3.0, 5.0)).is_none());
            assert!(!v.tile_shows(GRID_CENTER.x, GRID_CENTER.y, 1.0));
        }
    }

    #[test]
    fn fully_zoomed_in_the_globe_pans_like_the_flat_map() {
        // the middle, out of sight, follows a long pan, so nothing is out
        // of reach on any grid
        let close = zoom_for(1024.0);
        for (here, second_life) in [(DVec2::new(10000.5, 10000.5), false), (GRID_CENTER, true)] {
            let mut g = Globe::new(here, second_life, true);
            for _ in 0..6 {
                let v = g.view(rect(), close);
                g.drag(&v, vec2(-5.0e5, 0.0));
            }
            assert!(g.focus().x - here.x > TURN_REACH, "{second_life}: {:?}", g.focus());
            assert!(g.middle.distance(g.focus()) <= REACH + 1e-6);
        }
    }

    #[test]
    fn a_flight_on_second_life_reaches_a_place_past_the_turn_s_reach() {
        let mut g = Globe::new(GRID_CENTER, true, true);
        let far = GRID_CENTER + DVec2::new(2000.0, 300.0);
        let zoom = zoom_for(64.0);
        g.turn_to(far, zoom);
        let mut z = zoom;
        while let Some(next) = g.fly(1.0 / 60.0, z, 1000.0) {
            z = next;
        }
        assert!(g.focus().distance(far) < 1e-6);
        assert!(g.view(rect(), zoom).to_screen(far).is_some());
    }
}
