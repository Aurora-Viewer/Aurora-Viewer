//! The sky behind the world map's globe and Discover's planet: the real night
//! sky the world's sky draws (`aurora_render::stars`, the sky shader's `milky_way` in
//! env.wgsl), drawn with egui on a sphere far away.
//!
//! - The stars: the real sky's catalogue (Tycho-2 completed from Hipparcos)
//!   down to about magnitude 6, with its brightness and colour; the
//!   brightest get a faint glow.
//! - The Milky Way: the catalogue's map of the stars too faint to tell
//!   apart (glow, star count and colour on a grid of galactic longitude and
//!   latitude). Its glow is baked once into a smooth texture laid on the sky
//!   as a band, the haze; its counted stars become faint points, scattered
//!   texel by texel as densely as the map counts them (a sample of them),
//!   each drawn crisp. The sky shader draws its grain as sharp points too;
//!   baked into texels at the map's scale, a cell is a pixel or two and the
//!   grain turned to noise.
//!
//! The region's sun and moon stand in that sky where the region's sky puts
//! them over our position (`globe::Light`), drawn with the region sky's own
//! sun and moon textures (asked as interface images, the image only, never
//! its id); a sun without a texture is a drawn glow, as the world sky's
//! procedural disc. Seen only when behind the globe, at its rim or past it;
//! in front, they light its face. Discover's planet has the moon alone, at a
//! place of its own where it shows (`paint_moon`).
//!
//! The sky seen is the far half, behind the globe: a drag reads as the
//! camera going round the planet, so the sky drifts the other way from the
//! surface, and a zoom leaves it. The bake runs once, on the rayon pool;
//! until it is done the globe stands on plain space. The stars are placed on
//! the screen again only when the sky turns or the map changes size.

use super::globe::Light;
use aurora_render::stars::{MILKY_WAY_HEIGHT, MILKY_WAY_REACH, MILKY_WAY_WIDTH, milky_way_texels, real_stars};
use egui::{Color32, Mesh, Pos2, Rect, pos2, vec2};
use glam::{Mat3, Quat, Vec3};
use std::sync::{Arc, Once, OnceLock};

/// Stars fainter than this (the sky's intensity, about magnitude 6) are left
/// to the band's points.
const MIN_INTENSITY: f32 = 0.03;
/// The band's light (the sky shader's MW_GLOW and MW_HAZE): the haze keeps
/// its share, the points carry the rest. `BAND_GAIN` takes it to the map,
/// which shows it as it is where the world's sky goes through its exposure.
const MW_GLOW: f32 = 0.12;
const MW_HAZE: f32 = 0.45;
const BAND_GAIN: f32 = 1.6;
/// About how many of the Milky Way's counted stars are drawn as points, over
/// the whole sky (a fifth or so of them in view).
const BAND_POINTS: f32 = 26_000.0;
/// Quads of the band's mesh: around, and across its ±45° of latitude.
const BAND_LON: usize = 144;
const BAND_LAT: usize = 24;

/// J2000 equatorial to galactic (IAU 1958, Hipparcos values), the rows of
/// the sky shader's `milky_way`.
const EQ_TO_GAL: [[f32; 3]; 3] = [
    [-0.054_875_6, -0.873_437_1, -0.483_835],
    [0.494_109_4, -0.444_829_6, 0.746_982_2],
    [-0.867_666_1, -0.198_076_4, 0.455_983_8],
];

/// A star as the map draws it: direction in the globe's frame (-Z behind the
/// globe before any turn), half size (points), colour (premultiplied), and
/// whether it is drawn as a diamond (the catalogue's) or a square pixel (the
/// band's faint points, which stay steady as they move).
pub struct SkyStar {
    pub dir: Vec3,
    pub size: f32,
    pub color: Color32,
    pub catalogue: bool,
}

struct Baked {
    stars: Vec<SkyStar>,
    /// Shared with each texture made from it, never copied.
    band: Arc<egui::ColorImage>,
}

static BAKED: OnceLock<Baked> = OnceLock::new();
static BAKE: Once = Once::new();

/// Galactic frame -> the globe's frame: the galactic plane through the
/// middle of the sky behind the globe at 30° to the horizontal, the
/// galactic centre 25° from that middle towards the lower left, so that the
/// band's bright core shows just past a globe that fills the middle.
fn galactic_to_local() -> Mat3 {
    let tilt = 30f32.to_radians();
    let along = Vec3::new(tilt.cos(), tilt.sin(), 0.0);
    let back = -Vec3::Z;
    let pole = back.cross(along).normalize();
    let off = 25f32.to_radians();
    let centre = (back * off.cos() - along * off.sin()).normalize();
    Mat3::from_cols(centre, pole.cross(centre), pole)
}

fn equatorial_to_local() -> Mat3 {
    let m = Mat3::from_cols_array_2d(&EQ_TO_GAL).transpose();
    galactic_to_local() * m
}

fn srgb(x: f32) -> u8 {
    egui::ecolor::gamma_u8_from_linear_f32(x.clamp(0.0, 1.0))
}

/// The tint of the band's light from the map's colour index: dust reddens it
/// towards the centre (the sky shader's `milky_way`).
fn band_tint(bv100: f32) -> Vec3 {
    let warm = ((bv100 / 100.0 - 0.45) / 0.9).clamp(0.0, 1.0);
    Vec3::new(0.82, 0.88, 1.0).lerp(Vec3::new(1.0, 0.87, 0.70), warm)
}

/// The catalogue's stars, in the globe's frame.
pub fn bake_catalogue() -> Vec<SkyStar> {
    let to_local = equatorial_to_local();
    real_stars()
        .into_iter()
        .filter(|s| s.pos[3] >= MIN_INTENSITY)
        .map(|s| {
            let v = (s.pos[3] / 1.5).sqrt().clamp(0.25, 1.0);
            let c = Vec3::new(s.color[0], s.color[1], s.color[2]);
            let c = c / c.max_element().max(1e-4);
            SkyStar {
                dir: (to_local * Vec3::new(s.pos[0], s.pos[1], s.pos[2])).normalize(),
                size: 0.7 + 1.3 * v,
                color: Color32::from_rgb(srgb(c.x), srgb(c.y), srgb(c.z)).gamma_multiply(v),
                catalogue: true,
            }
        })
        .collect()
}

/// The Milky Way's map: its texels (glow, count x 16, colour index x 100).
fn band_texels() -> (Vec<u32>, usize, usize) {
    (milky_way_texels(), MILKY_WAY_WIDTH as usize, MILKY_WAY_HEIGHT as usize)
}

fn unpack(t: u32) -> Vec3 {
    Vec3::new((t & 255) as f32, ((t >> 8) & 255) as f32, ((t >> 16) & 255) as f32)
}

/// The haze: the band's glow at the haze's share, as an additive texture
/// (premultiplied, alpha 0) across galactic longitude -180° to 180° and up
/// latitude -45° to 45°, a texel of the map each.
pub fn bake_haze(texels: &[u32], w: usize, h: usize) -> egui::ColorImage {
    let pixels = texels
        .iter()
        .map(|&t| {
            let t = unpack(t);
            let glow = (t.x / 255.0) * (t.x / 255.0);
            let c = band_tint(t.z) * glow * MW_GLOW * BAND_GAIN * MW_HAZE;
            Color32::from_rgba_premultiplied(srgb(c.x), srgb(c.y), srgb(c.z), 0)
        })
        .collect();
    egui::ColorImage::new([w, h], pixels)
}

/// The band's faint points: in each texel, as many as the map counts there
/// (a share of them, `BAND_POINTS` in all), at random places inside it,
/// bright as the faint ones are (most very faint, a few less so), tinted as
/// the band with a little colour of their own.
pub fn bake_points(texels: &[u32], w: usize, h: usize) -> Vec<SkyStar> {
    let total: f32 = texels.iter().map(|&t| unpack(t).y / 16.0).sum();
    if total <= 0.0 {
        return Vec::new();
    }
    let share = BAND_POINTS / total;
    let to_local = galactic_to_local();
    let reach = MILKY_WAY_REACH.to_radians();
    let mut out = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let t = unpack(texels[y * w + x]);
            let expected = t.y / 16.0 * share;
            if expected <= 0.0 {
                continue;
            }
            let mut h64 = hash(x as u32, y as u32);
            let mut next = || {
                h64 = splitmix(h64);
                (h64 >> 40) as f32 / (1u64 << 24) as f32
            };
            let n = expected.floor() as u32 + u32::from(next() < expected.fract());
            for _ in 0..n {
                let l = ((x as f32 + next()) / w as f32 - 0.5) * std::f32::consts::TAU;
                let b = ((y as f32 + next()) / h as f32 * 2.0 - 1.0) * reach;
                let g = Vec3::new(b.cos() * l.cos(), b.cos() * l.sin(), b.sin());
                // faint ones the more numerous, as the shader's points
                let v = 0.10 + 0.45 * next().powi(3);
                let hue = next() - 0.5;
                let c = band_tint(t.z) * (Vec3::ONE + Vec3::new(0.15, 0.0, -0.15) * hue);
                let c = c / c.max_element();
                out.push(SkyStar {
                    dir: to_local * g,
                    size: 0.5,
                    color: Color32::from_rgb(srgb(c.x), srgb(c.y), srgb(c.z)).gamma_multiply(v),
                    catalogue: false,
                });
            }
        }
    }
    out
}

fn splitmix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// A fixed seed per texel: the same sky every time.
fn hash(x: u32, y: u32) -> u64 {
    splitmix((x as u64) << 32 | y as u64)
}

/// The sky's radius on screen: larger than the map, so that under a drag the
/// sky moves more slowly than the globe's middle, as if far away.
fn sky_radius(rect: Rect) -> f32 {
    rect.size().length() * 0.75
}

/// The baked sky, once ready; the first call starts the bake.
fn baked() -> Option<&'static Baked> {
    BAKE.call_once(|| {
        rayon::spawn(|| {
            let started = std::time::Instant::now();
            let (texels, w, h) = band_texels();
            let mut stars = bake_points(&texels, w, h);
            let faint = stars.len();
            stars.extend(bake_catalogue());
            let band = bake_haze(&texels, w, h);
            log::info!(
                "world map sky: {} catalogue stars, {} Milky Way points, haze {}x{}, baked in {} ms",
                stars.len() - faint,
                faint,
                band.size[0],
                band.size[1],
                started.elapsed().as_millis()
            );
            let _ = BAKED.set(Baked {
                stars,
                band: Arc::new(band),
            });
        });
    });
    BAKED.get()
}

/// The sun's and the moon's size on the map at a scale of 1 (points), and
/// the warm glow of a sun without a texture.
const SUN_SIZE: f32 = 64.0;
const MOON_SIZE: f32 = 40.0;
const SUN_GLOW: Color32 = Color32::from_rgb(0xFF, 0xF1, 0xD0);
const MOON_GLOW: Color32 = Color32::from_rgb(0xE6, 0xEC, 0xF5);

/// The region sky's sun and moon as the map shows them: their textures (once
/// loaded) and scales.
#[derive(Default)]
pub struct Bodies {
    pub sun: Option<egui::TextureHandle>,
    pub moon: Option<egui::TextureHandle>,
    pub sun_scale: f32,
    pub moon_scale: f32,
    /// The sky frame's moon brightness (0 hides the moon).
    pub moon_brightness: f32,
}

/// The sky's texture, uploaded the first time the globe shows and kept by
/// the world map from then on (going between the flat map and the globe
/// uploads nothing again), and this frame's sun and moon.
#[derive(Default)]
pub struct Sky {
    band: Option<egui::TextureHandle>,
    pub bodies: Bodies,
    /// The haze and the stars as last placed: a globe that does not turn
    /// (a zoom leaves the sky as it is) draws them again as they are,
    /// instead of placing tens of thousands of stars anew every frame.
    placed: Option<Placed>,
}

/// The sky's meshes for one turn of the sky and one map rect.
struct Placed {
    rot: Quat,
    rect: Rect,
    band: Option<Arc<Mesh>>,
    stars: Option<Arc<Mesh>>,
}

impl Sky {
    /// The haze, the stars, then the moon and the sun, turned by `rot`,
    /// behind whatever is painted next.
    pub fn paint(&mut self, painter: &egui::Painter, rect: Rect, rot: &Quat, light: Option<&Light>) {
        let Some(baked) = baked() else {
            painter.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            return;
        };
        if self.band.is_none() {
            let options = egui::TextureOptions {
                mipmap_mode: Some(egui::TextureFilter::Linear),
                ..egui::TextureOptions::LINEAR
            };
            let image = egui::ImageData::Color(baked.band.clone());
            self.band = Some(painter.ctx().load_texture("worldmap-milky-way", image, options));
        }
        if !self.placed.as_ref().is_some_and(|p| p.rot == *rot && p.rect == rect) {
            self.placed = Some(Placed {
                rot: *rot,
                rect,
                band: self.band.as_ref().and_then(|band| band_mesh(rot, rect, band.id())).map(Arc::new),
                stars: star_mesh(&baked.stars, rot, rect).map(Arc::new),
            });
        }
        if let Some(placed) = &self.placed {
            for mesh in [&placed.band, &placed.stars].into_iter().flatten() {
                painter.add(egui::Shape::mesh(mesh.clone()));
            }
        }
        if let Some(light) = light {
            self.paint_bodies(painter, rect, rot, light);
        }
    }

    /// The moon then the sun, each where the sky behind the globe has it.
    fn paint_bodies(&self, painter: &egui::Painter, rect: Rect, rot: &Quat, light: &Light) {
        let b = &self.bodies;
        let moon = (b.moon_brightness > 0.0).then_some((
            light.moon,
            b.moon.as_ref(),
            MOON_SIZE * b.moon_scale.clamp(0.25, 4.0),
            MOON_GLOW.gamma_multiply(b.moon_brightness.clamp(0.0, 1.0)),
        ));
        let sun = Some((light.sun, b.sun.as_ref(), SUN_SIZE * b.sun_scale.clamp(0.25, 4.0), SUN_GLOW));
        for (dir, tex, size, glow) in [moon, sun].into_iter().flatten() {
            paint_body(painter, rect, rot, dir, tex, size, glow);
        }
    }

    /// The moon alone, `size` points across at its usual scale, where the sky
    /// has `dir` (`direction`): Discover's planet, whose sky shows the moon
    /// whatever the hour of the region.
    pub fn paint_moon(&self, painter: &egui::Painter, rect: Rect, rot: &Quat, dir: Vec3, size: f32) {
        let size = size * self.bodies.moon_scale.clamp(0.5, 2.0);
        paint_body(painter, rect, rot, dir, self.bodies.moon.as_ref(), size, MOON_GLOW);
    }
}

/// The direction of the sky seen at `at` in `rect` while it is not turned.
pub fn direction(rect: Rect, at: Pos2) -> Vec3 {
    let v = (at - rect.center()) / sky_radius(rect).max(1.0);
    Vec3::new(v.x, -v.y, -(1.0 - v.length_sq()).max(0.0).sqrt()).normalize()
}

/// The sun or the moon where the sky behind the globe has it.
fn paint_body(painter: &egui::Painter, rect: Rect, rot: &Quat, dir: Vec3, tex: Option<&egui::TextureHandle>, size: f32, glow: Color32) {
    let Some((at, _)) = far_side(rot, rect.center(), sky_radius(rect), dir) else {
        return;
    };
    if !rect.expand(size).contains(at) {
        return;
    }
    // a soft glow around it, then its own texture or a drawn disc
    painter.add(radial(at, size * 1.6, glow.gamma_multiply(0.22)));
    match tex {
        Some(t) => {
            let r = Rect::from_center_size(at, vec2(size, size));
            painter.image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
        None => {
            painter.add(radial(at, size * 0.5, glow));
            painter.circle_filled(at, size * 0.16, glow);
        }
    }
}

/// A disc fading from `color` at its middle to nothing at `radius`.
fn radial(at: Pos2, radius: f32, color: Color32) -> Mesh {
    const SEGS: usize = 48;
    let mut mesh = Mesh::default();
    mesh.colored_vertex(at, color);
    for s in 0..SEGS {
        let a = s as f32 / SEGS as f32 * std::f32::consts::TAU;
        mesh.colored_vertex(at + vec2(a.cos(), a.sin()) * radius, Color32::TRANSPARENT);
    }
    for s in 0..SEGS {
        mesh.add_triangle(0, 1 + s as u32, 1 + ((s + 1) % SEGS) as u32);
    }
    mesh
}

/// A direction of the sky behind the globe -> screen, if it is on that side.
fn far_side(rot: &Quat, c: Pos2, sky: f32, dir: Vec3) -> Option<(Pos2, f32)> {
    let v = *rot * dir;
    (v.z < 0.0).then(|| (c + vec2(v.x, -v.y) * sky, v.z))
}

/// The haze as a mesh on the far half of the sky sphere.
fn band_mesh(rot: &Quat, rect: Rect, tex: egui::TextureId) -> Option<Mesh> {
    let c = rect.center();
    let sky = sky_radius(rect);
    let to_local = galactic_to_local();
    let reach = MILKY_WAY_REACH.to_radians();
    let mut mesh = Mesh::with_texture(tex);
    let n = BAND_LON + 1;
    let mut z = Vec::with_capacity(n * (BAND_LAT + 1));
    for j in 0..=BAND_LAT {
        let v = j as f32 / BAND_LAT as f32;
        let b = (v * 2.0 - 1.0) * reach;
        for i in 0..=BAND_LON {
            let u = i as f32 / BAND_LON as f32;
            let l = (u - 0.5) * std::f32::consts::TAU;
            let g = Vec3::new(b.cos() * l.cos(), b.cos() * l.sin(), b.sin());
            let d = *rot * (to_local * g);
            z.push(d.z);
            mesh.vertices.push(egui::epaint::Vertex {
                pos: c + vec2(d.x, -d.y) * sky,
                uv: pos2(u, v),
                color: Color32::WHITE,
            });
        }
    }
    let visible = rect.expand(2.0);
    for j in 0..BAND_LAT {
        for i in 0..BAND_LON {
            let a = j * n + i;
            let quad = [a, a + 1, a + n, a + n + 1];
            if !quad.iter().all(|&k| z[k] < 0.0) {
                continue;
            }
            let r = Rect::from_points(&quad.map(|k| mesh.vertices[k].pos));
            if !r.intersects(visible) {
                continue;
            }
            let [a, b, cc, d] = quad.map(|k| k as u32);
            mesh.add_triangle(a, b, d);
            mesh.add_triangle(a, d, cc);
        }
    }
    (!mesh.indices.is_empty()).then_some(mesh)
}

/// The stars behind the globe, in one mesh: the catalogue's as diamonds
/// (the brightest with a faint glow), the band's points as squares snapped
/// to the pixel grid, which keep one steady pixel as the sky turns.
fn star_mesh(stars: &[SkyStar], rot: &Quat, rect: Rect) -> Option<Mesh> {
    let c = rect.center();
    let sky = sky_radius(rect);
    let visible = rect.expand(4.0);
    let mut mesh = Mesh::default();
    let mut quad = |corners: [Pos2; 4], color: Color32| {
        let i = mesh.vertices.len() as u32;
        for p in corners {
            mesh.colored_vertex(p, color);
        }
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i, i + 2, i + 3);
    };
    for star in stars {
        let Some((at, _)) = far_side(rot, c, sky, star.dir) else {
            continue;
        };
        if !visible.contains(at) {
            continue;
        }
        if star.catalogue {
            let diamond = |s: f32| [at + vec2(0.0, -s), at + vec2(s, 0.0), at + vec2(0.0, s), at + vec2(-s, 0.0)];
            if star.size > 1.4 {
                quad(diamond(star.size * 2.6), star.color.gamma_multiply(0.10));
            }
            quad(diamond(star.size), star.color);
        } else {
            let p = pos2(at.x.floor(), at.y.floor());
            quad([p, p + vec2(1.0, 0.0), p + vec2(1.0, 1.0), p + vec2(0.0, 1.0)], star.color);
        }
    }
    (!mesh.indices.is_empty()).then_some(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_frames_are_rotations() {
        for m in [galactic_to_local(), equatorial_to_local()] {
            assert!((m.determinant() - 1.0).abs() < 1e-3);
            assert!((m * m.transpose()).abs_diff_eq(Mat3::IDENTITY, 1e-3));
        }
    }

    #[test]
    fn the_galactic_centre_sits_behind_the_globe_towards_the_lower_left() {
        // Sagittarius A*: RA 266.4°, Dec -28.9°
        let q = aurora_render::stars::equatorial(266.4f32.to_radians(), -28.9f32.to_radians());
        let d = equatorial_to_local() * q;
        let angle = (-d.z).clamp(-1.0, 1.0).acos().to_degrees();
        assert!((angle - 25.0).abs() < 1.0, "{angle}° from the middle behind");
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(1040.0, 640.0));
        let (at, _) = far_side(&Quat::IDENTITY, rect.center(), sky_radius(rect), d).expect("behind the globe");
        assert!(at.x < rect.center().x && at.y > rect.center().y, "{at:?}");
    }

    /// Discover's planet puts the moon at a point of its window.
    #[test]
    fn a_direction_of_the_sky_is_seen_where_it_was_taken() {
        let rect = Rect::from_min_size(pos2(40.0, 20.0), vec2(1180.0, 640.0));
        for at in [pos2(900.0, 110.0), pos2(60.0, 600.0), rect.center()] {
            let (seen, z) = far_side(&Quat::IDENTITY, rect.center(), sky_radius(rect), direction(rect, at)).expect("behind");
            assert!(seen.distance(at) < 0.01 && z < 0.0, "{seen:?} for {at:?}");
        }
    }

    #[test]
    fn a_drag_moves_the_sky_against_the_surface() {
        use super::super::globe::Globe;
        use glam::DVec2;
        // the globe seen whole, dragged down: its surface moves down...
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(1040.0, 640.0));
        let zoom = super::super::globe::min_zoom(rect) + 0.5;
        let mut g = Globe::new(DVec2::new(1024.0, 1024.0), true, true);
        let spot = DVec2::new(1024.0, 1024.0);
        let before = g.view(rect, zoom).to_screen(spot).unwrap();
        let star = -Vec3::Z;
        let sky = sky_radius(rect);
        let c = rect.center();
        let (s0, _) = far_side(&g.view(rect, zoom).rotation(), c, sky, star).expect("behind");
        let v = g.view(rect, zoom);
        g.drag(&v, vec2(0.0, 40.0));
        let after = g.view(rect, zoom).to_screen(spot).unwrap();
        let (s1, _) = far_side(&g.view(rect, zoom).rotation(), c, sky, star).expect("behind");
        assert!(after.y > before.y, "the surface moves down");
        // ...and the sky behind it moves up
        assert!(s1.y < s0.y, "the sky moves up: {s0:?} -> {s1:?}");
    }

    #[test]
    fn every_sky_gets_the_milky_way_not_only_the_first() {
        let started = std::time::Instant::now();
        while baked().is_none() {
            assert!(started.elapsed().as_secs() < 60, "the sky bake never finished");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(1040.0, 640.0));
        for i in 0..2 {
            let mut sky = Sky::default();
            let _ = crate::ui::login::test_output(ctx.run_ui(egui::RawInput::default(), |ui| {
                sky.paint(ui.painter(), rect, &Quat::IDENTITY, None);
            }));
            assert!(sky.band.is_some(), "sky {i} has no Milky Way texture");
        }
    }

    #[test]
    fn the_real_sky_fills_the_view() {
        let (texels, w, h) = band_texels();
        let mut stars = bake_points(&texels, w, h);
        let points = stars.len();
        assert!((20_000..32_000).contains(&points), "{points} band points");
        stars.extend(bake_catalogue());
        assert!(stars.len() - points > 2000, "{} catalogue stars", stars.len() - points);
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(1040.0, 640.0));
        let in_view = star_mesh(&stars, &Quat::IDENTITY, rect).map_or(0, |m| m.vertices.len() / 4);
        assert!(in_view > 1000, "{in_view} stars in view");
        let band = band_mesh(&Quat::IDENTITY, rect, egui::TextureId::Managed(1)).expect("the band crosses the view");
        assert!(band.indices.len() > 6 * 50);
    }

    #[test]
    fn the_haze_is_brightest_near_the_galactic_centre_and_dark_far_off_it() {
        let (texels, w, h) = band_texels();
        let haze = bake_haze(&texels, w, h);
        let lum = |x: usize, y: usize| {
            let c = haze.pixels[y * w + x];
            c.r() as u32 + c.g() as u32 + c.b() as u32
        };
        let patch = |cx: usize, cy: usize| -> f32 {
            let mut s = 0u32;
            for y in cy - 16..cy + 16 {
                for x in cx - 16..cx + 16 {
                    s += lum(x, y);
                }
            }
            s as f32 / 1024.0
        };
        let centre = patch(w / 2, h / 2);
        let high = patch(w / 2, h - 20);
        assert!(centre > 10.0, "the core is faint: {centre}");
        assert!(centre > 4.0 * high, "core {centre}, 40° off the plane {high}");
    }
}
