// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llinventory/llsettingssky.cpp, llinventory/llsettingssky.h,
//   newview/llvowlsky.cpp, newview/llvowlsky.h
//     Copyright (C) 2010-2017, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Night sky: the stars the sky shader draws (`sky_stars` in env.wgsl).
//!
//! Two catalogues share one storage buffer (`StarSky` in env.wgsl), the
//! Milky Way has a texture of its own (`milky_way_map`):
//!
//! - the real sky: the stars of `assets/stars/stars.bin` (Tycho-2, the
//!   brightest completed from Hipparcos; magnitude 6.5 and brighter), in
//!   J2000 equatorial coordinates, with their colour from the B-V index;
//! - the Milky Way: `assets/stars/milky_way.bin`, the fainter Tycho-2 stars
//!   on a grid of galactic longitude and latitude (their glow, colour and
//!   count), one packed `u32` per texel of a `R32Uint` texture the shader
//!   reads texel by texel (`milky_way_texels`);
//! - the Legacy Viewer's stars, a port of LLVOWLSky::initStars
//!   (indra/newview/llvowlsky.cpp, originally LGPL 2.1): 1,000 random stars
//!   on the upper half of the dome, in the region's frame.
//!
//! Each catalogue is sorted into the cells of a cube map (`FACE_CELLS` per
//! face edge). A star also goes into the neighbouring cells its point can
//! cover (`MARGIN`), so a sky pixel only reads the stars of its own cell. The
//! sky shader turns the view direction into the catalogue's frame with the
//! frame's `sky_stars` rotation (`StarFrame`), filled by the viewer.

use glam::Vec3;

/// Cells per edge of a cube face. Must match `STAR_FACE_CELLS` (env.wgsl).
pub const FACE_CELLS: u32 = 24;
/// Cells of one catalogue.
pub const CELLS: u32 = 6 * FACE_CELLS * FACE_CELLS;
/// Length of one catalogue's cell table (`CELLS + 1` offsets, padded to 16
/// bytes). Must match `STAR_CELL_TABLE` (env.wgsl).
pub const CELL_TABLE: u32 = (CELLS + 1).div_ceil(4) * 4;
/// Catalogue index of the real sky, then of the Legacy Viewer's stars.
pub const REAL: u32 = 0;
pub const LEGACY: u32 = 1;
const CATALOGUES: u32 = 2;
/// Angular radius (radians) of the widest star point the shader draws: a
/// star is also listed in every cell within it. Wide enough for a whole
/// three-sigma point even in the reflection probes' irradiance capture
/// (128 pixels for 90°); there, only the brightest stars' points and glows
/// are cut. Must match `STAR_MARGIN`.
pub const MARGIN: f32 = 0.025;

/// The star table, built into the viewer (`scripts/generate-star-catalog.py`).
static CATALOGUE: &[u8] = include_bytes!("../../../assets/stars/stars.bin");
const MAGIC: &[u8; 8] = b"AURSTAR1";
const NO_COLOUR: i16 = 32767;

/// One star as the shader reads it (`GpuStar` in env.wgsl).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GpuStar {
    /// Unit direction in the catalogue's frame, then the brightness: for
    /// the real sky the point's light summed over its pixels (`flux`), for
    /// the Legacy Viewer's stars the peak intensity.
    pub pos: [f32; 4],
    /// Linear colour (luminance 1), then the point's size (sigma): in
    /// pixels for the real sky, an angle in the sky for the Legacy stars.
    pub color: [f32; 4],
}

/// A star of the table, decoded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CatalogueStar {
    /// Right ascension and declination (radians, J2000).
    pub ra: f32,
    pub dec: f32,
    pub magnitude: f32,
    /// B-V colour index, `None` when the catalogue has none.
    pub bv: Option<f32>,
}

/// Decodes `stars.bin` (format in scripts/generate-star-catalog.py).
pub fn parse(bytes: &[u8]) -> Result<Vec<CatalogueStar>, String> {
    let header = bytes.get(..12).ok_or("star table: too short")?;
    if &header[..8] != MAGIC {
        return Err("star table: bad magic".into());
    }
    let count = u32::from_le_bytes([header[8], header[9], header[10], header[11]]) as usize;
    let body = &bytes[12..];
    if body.len() != count * 8 {
        return Err(format!("star table: {} bytes for {count} stars", body.len()));
    }
    Ok(body
        .as_chunks::<8>()
        .0
        .iter()
        .map(|c| {
            let ra = u16::from_le_bytes([c[0], c[1]]);
            let dec = i16::from_le_bytes([c[2], c[3]]);
            let mag = i16::from_le_bytes([c[4], c[5]]);
            let bv = i16::from_le_bytes([c[6], c[7]]);
            CatalogueStar {
                ra: ra as f32 / 65536.0 * std::f32::consts::TAU,
                dec: (dec as f32 / 32767.0 * 90.0).to_radians(),
                magnitude: mag as f32 / 100.0,
                bv: (bv != NO_COLOUR).then_some(bv as f32 / 1000.0),
            }
        })
        .collect())
}

/// The Milky Way map, built into the viewer (`scripts/generate-star-catalog.py`).
static MILKY_WAY: &[u8] = include_bytes!("../../../assets/stars/milky_way.bin");
const MILKY_WAY_MAGIC: &[u8; 8] = b"AURMWAY2";
/// Texels of the Milky Way map across (galactic longitude, -180° to 180°)
/// and down (latitude, -`MILKY_WAY_REACH` to +). Must match `MW_WIDTH`,
/// `MW_HEIGHT` and `MW_REACH` (env.wgsl).
pub const MILKY_WAY_WIDTH: u32 = 2048;
pub const MILKY_WAY_HEIGHT: u32 = 512;
pub const MILKY_WAY_REACH: f32 = 45.0;
const MILKY_WAY_TEXELS: usize = (MILKY_WAY_WIDTH * MILKY_WAY_HEIGHT) as usize;

/// Decodes `milky_way.bin` (format in scripts/generate-star-catalog.py)
/// into the texels the sky shader reads: bits 0..7 the glow (square root
/// of the light), 8..15 the grain (stars of V 6.5 to 9.5 per texel, x 16),
/// 16..23 the B-V colour index x 100, spread from its coarse grid.
pub fn parse_milky_way(bytes: &[u8]) -> Result<Vec<u32>, String> {
    use std::io::Read;
    let header = bytes.get(..32).ok_or("Milky Way map: too short")?;
    if &header[..8] != MILKY_WAY_MAGIC {
        return Err("Milky Way map: bad magic".into());
    }
    let word = |i: usize| u32::from_le_bytes([header[i], header[i + 1], header[i + 2], header[i + 3]]);
    let (width, height, reach) = (word(8), word(12), f32::from_bits(word(16)));
    let (cw, ch, length) = (word(20) as usize, word(24) as usize, word(28) as usize);
    if width != MILKY_WAY_WIDTH || height != MILKY_WAY_HEIGHT || reach != MILKY_WAY_REACH || cw == 0 || ch == 0 {
        return Err(format!("Milky Way map: {width} x {height} within {reach}°, not the shader's"));
    }
    let packed = bytes.get(32..32 + length).ok_or("Milky Way map: truncated")?;
    let mut raw = Vec::with_capacity(MILKY_WAY_TEXELS * 2 + cw * ch);
    flate2::read::ZlibDecoder::new(packed)
        .read_to_end(&mut raw)
        .map_err(|e| format!("Milky Way map: {e}"))?;
    if raw.len() != MILKY_WAY_TEXELS * 2 + cw * ch {
        return Err(format!("Milky Way map: {} bytes unpacked", raw.len()));
    }
    let (texels, colour) = raw.split_at(MILKY_WAY_TEXELS * 2);
    let (w, h) = (MILKY_WAY_WIDTH as usize, MILKY_WAY_HEIGHT as usize);
    // the colour grid's value at a texel: bilinear between the centres of
    // its cells (longitude wraps)
    let colour_at = |x: usize, y: usize| -> u32 {
        let fx = (x as f32 + 0.5) * cw as f32 / w as f32 - 0.5;
        let fy = ((y as f32 + 0.5) * ch as f32 / h as f32 - 0.5).clamp(0.0, (ch - 1) as f32);
        let (x0, y0) = (fx.floor(), fy.floor());
        let (tx, ty) = (fx - x0, fy - y0);
        let xa = (x0 as i64).rem_euclid(cw as i64) as usize;
        let xb = (xa + 1) % cw;
        let ya = y0 as usize;
        let yb = (ya + 1).min(ch - 1);
        let c = |x: usize, y: usize| colour[y * cw + x] as f32;
        let top = c(xa, ya) + (c(xb, ya) - c(xa, ya)) * tx;
        let bottom = c(xa, yb) + (c(xb, yb) - c(xa, yb)) * tx;
        (top + (bottom - top) * ty).round() as u32
    };
    Ok(texels
        .as_chunks::<2>()
        .0
        .iter()
        .enumerate()
        .map(|(i, t)| u16::from_le_bytes(*t) as u32 | colour_at(i % w, i / w) << 16)
        .collect())
}

/// The Milky Way map's texels (`milky_way_map` in env.wgsl: `R32Uint`,
/// `MILKY_WAY_WIDTH` x `MILKY_WAY_HEIGHT`, row by row); a dark sky when the
/// built-in map is damaged.
pub fn milky_way_texels() -> Vec<u32> {
    parse_milky_way(MILKY_WAY).unwrap_or_else(|e| {
        log::error!("{e}: the night sky has no Milky Way");
        vec![0; MILKY_WAY_TEXELS]
    })
}

/// Unit vector of an equatorial position: x towards the March equinox,
/// z towards the north celestial pole.
pub fn equatorial(ra: f32, dec: f32) -> Vec3 {
    Vec3::new(dec.cos() * ra.cos(), dec.cos() * ra.sin(), dec.sin())
}

/// Light of a magnitude 6.5 star's point (linear, summed over its pixels):
/// the faintest stars just show over a dark night sky.
const FAINT_FLUX: f32 = 0.05;
/// How much of the real brightness range is kept: 1 would be the whole of
/// it (Sirius 1,500 times a magnitude 6.5 star), 0.85 about 500 times. The
/// bright stars' cores go white past the tone mapping either way; what tells
/// them apart is the size of their glow (`sky_stars` in env.wgsl), which
/// grows with this light.
const FLUX_RANGE: f32 = 0.85;

/// Light (linear, summed over the point) of a star of this visual
/// magnitude.
pub fn flux(magnitude: f32) -> f32 {
    FAINT_FLUX * 10f32.powf(-0.4 * FLUX_RANGE * (magnitude - 6.5))
}

/// Size of every real star's sharp core, in pixels (sigma of its
/// Gaussian): a point source, the same for all; the bright stars look
/// larger by their glow, not by a wider core.
pub const CORE_SIGMA: f32 = 0.55;

/// Share of its colour a star shows (0 grey, 1 its black body colour) at
/// this magnitude: the eye sees no colour in the faint stars (rod vision)
/// and clear colour in the brightest (Betelgeuse orange, Rigel blue-white).
pub fn saturation(magnitude: f32) -> f32 {
    (0.75 - 0.12 * (magnitude - 1.0)).clamp(0.2, 0.75)
}

/// Colour (linear, luminance 1) of a star of this B-V index and magnitude.
/// Temperature from Ballesteros (2012), black body colour from Tanner
/// Helland's fit, then desaturated by `saturation`.
pub fn colour(bv: Option<f32>, magnitude: f32) -> Vec3 {
    let Some(bv) = bv else {
        return Vec3::ONE;
    };
    let bv = bv.clamp(-0.4, 2.0);
    let t = 4600.0 * (1.0 / (0.92 * bv + 1.7) + 1.0 / (0.92 * bv + 0.62));
    let t = t / 100.0;
    let r = if t <= 66.0 { 255.0 } else { 329.7 * (t - 60.0).powf(-0.1332) };
    let g = if t <= 66.0 {
        99.47 * t.ln() - 161.12
    } else {
        288.12 * (t - 60.0).powf(-0.0755)
    };
    let b = if t >= 66.0 {
        255.0
    } else if t <= 19.0 {
        0.0
    } else {
        138.52 * (t - 10.0).ln() - 305.04
    };
    let srgb = Vec3::new(r, g, b).clamp(Vec3::ZERO, Vec3::splat(255.0)) / 255.0;
    let linear = srgb.powf(2.2);
    let luma = linear.dot(Vec3::new(0.2126, 0.7152, 0.0722)).max(1e-4);
    let c = linear / luma;
    let s = saturation(magnitude);
    (c * s + Vec3::splat(1.0 - s)).min(Vec3::splat(2.0))
}

/// The real sky's stars, brightest first.
pub fn real_stars() -> Vec<GpuStar> {
    let stars = match parse(CATALOGUE) {
        Ok(s) => s,
        Err(e) => {
            log::error!("{e}: the night sky has no stars");
            Vec::new()
        }
    };
    stars
        .iter()
        .map(|s| {
            let d = equatorial(s.ra, s.dec);
            let c = colour(s.bv, s.magnitude);
            GpuStar {
                pos: [d.x, d.y, d.z, flux(s.magnitude)],
                color: [c.x, c.y, c.z, CORE_SIGMA],
            }
        })
        .collect()
}

/// The Legacy Viewer's 1,000 stars (LLVOWLSky::initStars): a random
/// direction on the upper half of the dome, an intensity
/// `min(rand² + 0.1, 1)` and a colour between white and pale green
/// (`r, b` in 0.75..1, `g` 1). Their random generator is not
/// reproducible; this one is seeded so that the sky is the same each run.
pub fn legacy_stars() -> Vec<GpuStar> {
    let mut frand = xorshift(0x5EED_57A5);
    // the sizes from a generator of their own: the sky keeps its stars
    let mut size = xorshift(0x51E5_0F57);
    (0..1000)
        .map(|_| {
            let d = Vec3::new(frand() - 0.5, frand() - 0.5, frand() / 2.0).normalize_or(Vec3::Z);
            let i = (frand().powi(2) + 0.1).min(1.0);
            let c = Vec3::new(0.75 + frand() * 0.25, 1.0, 0.75 + frand() * 0.25);
            GpuStar {
                pos: [d.x, d.y, d.z, i * 1.6],
                color: [c.x, c.y, c.z, legacy_sigma(size())],
            }
        })
        .collect()
}

/// A seeded xorshift32 giving numbers in 0..1.
fn xorshift(mut seed: u32) -> impl FnMut() -> f32 {
    move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed >> 8) as f32 / (1u32 << 24) as f32
    }
}

/// Angular size (sigma, radians) of a Legacy Viewer star from a random
/// `r` in 0..1: LLVOWLSky::updateStarGeometry draws each star as a quad of
/// 16 to 36 m on a sky dome of 15 km (LLSettingsSky::DOME_RADIUS), whose
/// soft sprite is taken as three sigmas wide. A size in the sky, not in
/// pixels: the stars grow when the camera zooms in, as there. The shader
/// keeps them at least 0.75 px wide, their size at the usual field of view.
pub fn legacy_sigma(r: f32) -> f32 {
    (16.0 + r * 20.0) / 15_000.0 / 3.0
}

/// Cell of a direction (any length). Mirrors `star_cell` in env.wgsl.
pub fn cell_of(q: Vec3) -> u32 {
    let a = q.abs();
    let (face, u, v, m) = if a.x >= a.y && a.x >= a.z {
        (if q.x >= 0.0 { 0 } else { 1 }, q.y, q.z, a.x)
    } else if a.y >= a.z {
        (if q.y >= 0.0 { 2 } else { 3 }, q.x, q.z, a.y)
    } else {
        (if q.z >= 0.0 { 4 } else { 5 }, q.x, q.y, a.z)
    };
    let n = FACE_CELLS as f32;
    let m = m.max(1e-20);
    let cx = ((u / m * 0.5 + 0.5) * n).floor().clamp(0.0, n - 1.0) as u32;
    let cy = ((v / m * 0.5 + 0.5) * n).floor().clamp(0.0, n - 1.0) as u32;
    face * FACE_CELLS * FACE_CELLS + cy * FACE_CELLS + cx
}

/// Cells a star's point can reach: its own and those within `MARGIN`.
fn cells_around(d: Vec3, out: &mut Vec<u32>) {
    out.clear();
    out.push(cell_of(d));
    let side = if d.z.abs() < 0.9 { Vec3::Z } else { Vec3::X };
    let e1 = d.cross(side).normalize();
    let e2 = d.cross(e1);
    // rings out to a little past the margin, closer than a cell's corner
    // can slip between two samples
    for ring in [0.25, 0.5, 0.75, 1.0, 1.08] {
        for k in 0..32 {
            let a = k as f32 / 32.0 * std::f32::consts::TAU;
            let p = d + (e1 * a.cos() + e2 * a.sin()) * (MARGIN * ring);
            let c = cell_of(p);
            if !out.contains(&c) {
                out.push(c);
            }
        }
    }
}

/// Sorts one catalogue into its cells: the offsets (`CELLS + 1`, padded to
/// `CELL_TABLE`, relative to `base`) and the stars, repeated in each cell
/// they reach.
fn bin(stars: &[GpuStar], base: u32) -> (Vec<u32>, Vec<GpuStar>) {
    let mut lists: Vec<Vec<u32>> = vec![Vec::new(); CELLS as usize];
    let mut around = Vec::new();
    for (i, s) in stars.iter().enumerate() {
        cells_around(Vec3::new(s.pos[0], s.pos[1], s.pos[2]), &mut around);
        for &c in &around {
            lists[c as usize].push(i as u32);
        }
    }
    let mut table = Vec::with_capacity(CELL_TABLE as usize);
    let mut out = Vec::new();
    for list in &lists {
        table.push(base + out.len() as u32);
        out.extend(list.iter().map(|&i| stars[i as usize]));
    }
    table.push(base + out.len() as u32);
    table.resize(CELL_TABLE as usize, base + out.len() as u32);
    (table, out)
}

/// Contents of the star buffer: both cell tables, then the stars.
pub fn buffer_contents() -> Vec<u8> {
    let (real_table, real) = bin(&real_stars(), 0);
    let (legacy_table, legacy) = bin(&legacy_stars(), real.len() as u32);
    let mut bytes = Vec::with_capacity((CATALOGUES * CELL_TABLE) as usize * 4 + (real.len() + legacy.len()) * 32);
    bytes.extend_from_slice(bytemuck::cast_slice(&real_table));
    bytes.extend_from_slice(bytemuck::cast_slice(&legacy_table));
    bytes.extend_from_slice(bytemuck::cast_slice(&real));
    bytes.extend_from_slice(bytemuck::cast_slice(&legacy));
    bytes
}

/// What the sky shader needs to place the stars, for one frame
/// (`sky_stars` of the frame uniforms).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StarFrame {
    /// Which catalogue (`REAL`, `LEGACY`), `None`: no stars.
    pub catalogue: Option<u32>,
    /// Columns of the rotation from the catalogue's frame to the region's
    /// (x east, y north, z up): the region directions of the catalogue's
    /// x, y and z axes.
    pub axes: [Vec3; 3],
    /// Strength of the Milky Way (0: none).
    pub milky_way: f32,
    /// Brightness of the stars (Preferences, "Star brightness"; 1: the
    /// catalogue's own).
    pub gain: f32,
}

impl Default for StarFrame {
    fn default() -> Self {
        StarFrame {
            catalogue: None,
            axes: [Vec3::X, Vec3::Y, Vec3::Z],
            milky_way: 0.0,
            gain: 1.0,
        }
    }
}

impl StarFrame {
    /// The three `vec4` of the frame uniforms: the axes, then in w the
    /// catalogue (-1: none), the Milky Way and the stars' gain.
    pub fn uniform(&self) -> [[f32; 4]; 3] {
        let cat = self.catalogue.map_or(-1.0, |c| c as f32);
        [
            self.axes[0].extend(cat).to_array(),
            self.axes[1].extend(self.milky_way).to_array(),
            self.axes[2].extend(self.gain).to_array(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_holds_the_naked_eye_sky_brightest_first() {
        let stars = parse(CATALOGUE).expect("built-in table");
        assert!((8000..10000).contains(&stars.len()), "{} stars", stars.len());
        // Sirius: RA 6h45m, Dec -16.7°, magnitude -1.46
        let sirius = stars[0];
        assert!((sirius.ra.to_degrees() - 101.29).abs() < 0.1, "{sirius:?}");
        assert!((sirius.dec.to_degrees() + 16.72).abs() < 0.1, "{sirius:?}");
        assert!(sirius.magnitude < -1.4);
        assert!(stars.windows(2).all(|w| w[0].magnitude <= w[1].magnitude));
        assert!(stars.iter().all(|s| s.magnitude <= 6.5));
        // Polaris sits within a degree of the pole
        assert!(stars.iter().any(|s| s.magnitude < 2.1 && s.dec.to_degrees() > 89.0));
        // the stars too bright for Tycho-2 keep their colour (Hipparcos):
        // Arcturus orange, once, and Capella yellow
        let near = |ra: f32, dec: f32| {
            let d = equatorial(ra.to_radians(), dec.to_radians());
            stars
                .iter()
                .filter(move |s| s.magnitude < 3.0 && equatorial(s.ra, s.dec).dot(d) > 0.9999)
                .collect::<Vec<_>>()
        };
        let arcturus = near(213.92, 19.18);
        assert_eq!(arcturus.len(), 1, "{arcturus:?}");
        assert!(arcturus[0].bv.is_some_and(|bv| bv > 1.1), "{arcturus:?}");
        let capella = near(79.17, 46.0);
        assert!(capella.iter().all(|s| s.bv.is_some_and(|bv| bv > 0.6)), "{capella:?}");
    }

    #[test]
    fn a_damaged_table_is_refused() {
        assert!(parse(b"AURSTAR1").is_err());
        assert!(parse(b"NOTSTARS\x01\0\0\0abcdefgh").is_err());
        assert!(parse(b"AURSTAR1\x02\0\0\0abcdefgh").is_err());
        assert_eq!(parse(b"AURSTAR1\0\0\0\0").map(|s| s.len()), Ok(0));
    }

    #[test]
    fn colours_go_from_blue_to_orange() {
        let rigel = colour(Some(-0.03), 0.13);
        let sun = colour(Some(0.65), 0.13);
        let betelgeuse = colour(Some(1.85), 0.13);
        assert!(rigel.z > rigel.x, "{rigel}");
        assert!(betelgeuse.x > betelgeuse.z, "{betelgeuse}");
        assert!(sun.x > sun.z && sun.x - sun.z < betelgeuse.x - betelgeuse.z);
        assert_eq!(colour(None, 0.0), Vec3::ONE);
    }

    /// The same orange star: clearly coloured when bright, nearly grey when
    /// faint, as the eye sees them.
    #[test]
    fn faint_stars_show_less_colour() {
        let warmth = |m: f32| {
            let c = colour(Some(1.6), m);
            c.x - c.z
        };
        assert!(warmth(0.5) > 2.0 * warmth(6.0), "{} {}", warmth(0.5), warmth(6.0));
        assert!(warmth(6.0) > 0.0);
        assert_eq!(saturation(-1.5), saturation(1.0));
        assert_eq!(saturation(6.5), saturation(9.0));
    }

    /// Each magnitude is the same factor brighter than the next, over the
    /// whole catalogue: no cap that would make Sirius and Vega alike.
    #[test]
    fn brighter_stars_carry_more_light_without_a_cap() {
        let step = flux(0.0) / flux(1.0);
        assert!((flux(-1.46) / flux(-0.46) - step).abs() < 1e-3);
        assert!((flux(5.5) / flux(6.5) - step).abs() < 1e-3);
        assert!((2.0..2.5).contains(&step), "{step}");
        assert_eq!(flux(6.5), FAINT_FLUX);
        assert!(flux(-1.46) > 300.0 * flux(6.5));
    }

    #[test]
    fn every_star_is_found_from_any_pixel_of_its_point() {
        let stars = real_stars();
        let (table, binned) = bin(&stars, 0);
        let cell_has = |q: Vec3, s: &GpuStar| {
            let c = cell_of(q) as usize;
            binned[table[c] as usize..table[c + 1] as usize].contains(s)
        };
        for s in stars.iter().step_by(7) {
            let d = Vec3::new(s.pos[0], s.pos[1], s.pos[2]);
            let e1 = d.any_orthonormal_vector();
            let e2 = d.cross(e1);
            for k in 0..24 {
                let a = k as f32 / 24.0 * std::f32::consts::TAU;
                for r in [0.0, 0.3, 0.6, 0.95] {
                    let q = (d + (e1 * a.cos() + e2 * a.sin()) * MARGIN * r).normalize();
                    assert!(cell_has(q, s), "star {d} missed at {q}");
                }
            }
        }
    }

    #[test]
    fn the_cell_tables_cover_the_stars_in_order() {
        let bytes = buffer_contents();
        let words: &[u32] = bytemuck::cast_slice(&bytes[..(2 * CELL_TABLE * 4) as usize]);
        let stars = (bytes.len() - words.len() * 4) / 32;
        let real = &words[..CELL_TABLE as usize];
        let legacy = &words[CELL_TABLE as usize..];
        assert_eq!(real[0], 0);
        assert!(real.windows(2).all(|w| w[0] <= w[1]));
        assert!(legacy.windows(2).all(|w| w[0] <= w[1]));
        assert_eq!(legacy[0], real[CELLS as usize]);
        assert_eq!(legacy[CELLS as usize] as usize, stars);
        // the stars start on a 16-byte boundary, as WGSL lays out `StarSky`
        assert_eq!(words.len() * 4 % 16, 0);
    }

    /// The map's glow (0..1, linear) at a galactic longitude and latitude
    /// (degrees), averaged over a few texels.
    fn glow(map: &[u32], l: f32, b: f32) -> f32 {
        let (w, h) = (MILKY_WAY_WIDTH as i32, MILKY_WAY_HEIGHT as i32);
        let x = ((l + 180.0) / 360.0 * w as f32) as i32;
        let y = ((b + MILKY_WAY_REACH) / (2.0 * MILKY_WAY_REACH) * h as f32) as i32;
        let mut sum = 0.0;
        for dy in -2..=2 {
            for dx in -2..=2 {
                let t = map[((y + dy).clamp(0, h - 1) * w + (x + dx).rem_euclid(w)) as usize];
                sum += ((t & 255) as f32 / 255.0).powi(2);
            }
        }
        sum / 25.0
    }

    #[test]
    fn the_milky_way_is_bright_in_sagittarius_and_dark_in_the_rift() {
        let map = parse_milky_way(MILKY_WAY).expect("built-in map");
        assert_eq!(map.len(), MILKY_WAY_TEXELS);
        // the star clouds of Sagittarius (within 8° of the centre, south of
        // the plane, between its dust lanes) are the brightest of the sky:
        // brighter than Crux's band (l 296°), far brighter than the faint
        // band towards the anticentre (Auriga)
        let sagittarius = (-8..=8)
            .step_by(2)
            .flat_map(|l| (-10..=2).step_by(2).map(move |b| (l, b)))
            .map(|(l, b)| glow(&map, l as f32, b as f32))
            .fold(0.0, f32::max);
        assert!(sagittarius > glow(&map, -64.0, -1.0), "{sagittarius}");
        assert!(sagittarius > 4.0 * glow(&map, 178.0, 0.0), "{sagittarius}");
        // far from the plane: nothing
        assert!(glow(&map, 0.0, -42.0) < 0.02);
        // the Great Rift in Aquila (l 30°, b 3°) is far darker than the
        // band just south of it (b -4°), and the Coalsack (l 301°, b -1°)
        // than the band beside it in Crux (l 296°)
        assert!(glow(&map, 30.0, 3.0) * 3.0 < glow(&map, 30.0, -4.0));
        assert!(glow(&map, -59.0, -1.0) * 2.0 < glow(&map, -64.0, -1.0));
        // the faint stars' colour: dust reddens the centre
        let colour = |l: f32, b: f32| {
            let x = ((l + 180.0) / 360.0 * MILKY_WAY_WIDTH as f32) as usize;
            let y = ((b + MILKY_WAY_REACH) / (2.0 * MILKY_WAY_REACH) * MILKY_WAY_HEIGHT as f32) as usize;
            (map[y * MILKY_WAY_WIDTH as usize + x] >> 16 & 255) as f32 / 100.0
        };
        assert!((0.2..1.6).contains(&colour(2.0, -6.0)));
        // the grain follows the stars: more in the band than above it
        let grain = |l: f32, b: f32| {
            let x = ((l + 180.0) / 360.0 * MILKY_WAY_WIDTH as f32) as usize;
            let y = ((b + MILKY_WAY_REACH) / (2.0 * MILKY_WAY_REACH) * MILKY_WAY_HEIGHT as f32) as usize;
            map[y * MILKY_WAY_WIDTH as usize + x] >> 8 & 255
        };
        assert!(grain(-75.0, 0.0) > grain(-75.0, 30.0));
    }

    #[test]
    fn a_damaged_milky_way_is_refused() {
        assert!(parse_milky_way(b"AURMWAY2").is_err());
        let mut wrong = MILKY_WAY.to_vec();
        wrong[8] ^= 1; // another width than the shader's
        assert!(parse_milky_way(&wrong).is_err());
        let cut = &MILKY_WAY[..MILKY_WAY.len() - 100];
        assert!(parse_milky_way(cut).is_err());
    }

    #[test]
    fn the_shader_reads_the_map_at_its_size() {
        let env = include_str!("shaders/env.wgsl");
        assert!(env.contains(&format!("const MW_WIDTH: u32 = {MILKY_WAY_WIDTH}u;")));
        assert!(env.contains(&format!("const MW_HEIGHT: u32 = {MILKY_WAY_HEIGHT}u;")));
        assert!(env.contains("@binding(25) var milky_way_map: texture_2d<u32>;"));
        assert_eq!(milky_way_texels().len(), MILKY_WAY_TEXELS);
        let reach = env.split("const MW_REACH: f32 = ").nth(1).and_then(|r| r.split(';').next());
        let reach: f32 = reach.and_then(|r| r.trim().parse().ok()).expect("MW_REACH");
        assert!((reach - MILKY_WAY_REACH.to_radians()).abs() < 1e-6);
    }

    #[test]
    fn legacy_stars_stay_on_the_upper_half_of_the_dome() {
        let stars = legacy_stars();
        assert_eq!(stars.len(), 1000);
        assert!(stars.iter().all(|s| s.pos[2] >= 0.0 && s.pos[3] > 0.0));
        assert_eq!(stars, legacy_stars());
        // quads of 16 to 36 m on the 15 km dome, a size in the sky: about
        // a third of a pixel to a pixel of a 1080-line view with a 60° field
        let (small, large) = (legacy_sigma(0.0), legacy_sigma(1.0));
        assert!(stars.iter().all(|s| (small..=large).contains(&s.color[3])));
        let pixel = 60f32.to_radians() / 1080.0;
        assert!((0.3..0.45).contains(&(small / pixel)) && (0.75..0.9).contains(&(large / pixel)));
    }
}
