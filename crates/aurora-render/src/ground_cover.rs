//! Ground cover prototype (Aurora's own; no reference viewer has it): grass,
//! flowers, small bushes and pebbles grown on the terrain around the camera,
//! drawn by this viewer only, from the terrain it already has (nothing read
//! from or written to the grid).
//!
//! Preferences › Graphics "Ground cover", off by default
//! (`AURORA_GROUND_COVER` over it for a launch: `0`, `1`, or a density such
//! as `0.5` or `2`); the frame carries it (`FrameParams::ground_cover`).
//! While it is off nothing of it exists: its shaders are a module of their
//! own ([`shader_source`]), not a part of the scene's, compiled on a worker
//! thread the first frame it is on (renderer.rs `follow_ground_cover`), and
//! its pipelines, its maps, the prints and the heights it had kept go the
//! frame it is turned off. While it is on, the weather's shelter map and terrain
//! heights are kept (renderer.rs `rain_shelter`, the viewer's
//! `update_rain_ground`), and after the shelter map the terrain is drawn
//! once more from straight above into the ground map (`fs_ground_map`,
//! shaders/ground_cover.wgsl): its colour as drawn, the "pixel below" each
//! tuft. `vs_ground_cover` then grows one tuft a cell of a grid fixed in
//! the world (cells `SPACING` apart at the usual density, within
//! `REACH` of the camera at most), of the kind and colour the map says, in a
//! pass of its own before scene pass B (it writes the depth, as deep snow without its prepass).
//!
//! Prototype limits: it casts no shadow, is not in the depth prepass (no
//! ambient occlusion, reflections nor motion vectors of its own), and every
//! cell runs its vertex shader (a compute pass culling the cells first
//! would draw only the tufts that grow).

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};

/// The ground map's texels a side: the shelter map's 80 m at about 8 cm.
pub const MAP_PX: u32 = 1024;
/// The ground map's format: linear colour, encoded (alpha 1 on terrain).
pub const MAP_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// Its second target: the terrain's own height (m) where it is drawn, as
/// rasterized from the shelter map's view (what is over the terrain, a
/// floor, a path, is judged against it, not against the coarser heights
/// the tufts stand on).
pub const HEIGHT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
/// The height target's clear: no terrain.
pub const NO_HEIGHT: f64 = -1.0e9;
/// A cell's side (m): 256 / 0.32 = 800 cells a region, so that the grid
/// keeps its cells when the region coordinates move by a region.
pub const SPACING: f32 = 0.32;
/// How far tufts grow from the camera (m), inside the shelter map's 40 m.
pub const REACH: f32 = 36.0;
/// The distances Preferences offers (m). No farther than [`REACH`]: what
/// tells a floor from the ground is the weather's shelter map, 80 m a side
/// around the camera, and every cell in the square runs its vertex shader.
pub const DISTANCES: std::ops::RangeInclusive<f32> = 10.0..=REACH;
/// The densities Preferences offers (1 the default look).
pub const DENSITIES: std::ops::RangeInclusive<f32> = 0.25..=2.0;
/// The vertices of one tuft's draw (ground_cover.wgsl `GC_PARTS` parts of
/// `GC_PART_VERTICES`).
pub const VERTICES: u32 = 5 * 18;

/// shaders/ground_cover.wgsl as built (`AURORA_SHADER_RELOAD` reads the
/// checkout's instead).
pub(crate) const WGSL: &str = include_str!("shaders/ground_cover.wgsl");

/// With no snow, the footprints fill in as if this much snow fell a second
/// (the viewer's `fallen` units), so that trodden grass springs back: a
/// third of the way up in about 4 s, nearly all in 30 s, the print gone
/// after 35 s. It is also what dates a print (`touches`).
pub const SPRING: f32 = 24.0;
/// How long a tuft jiggles once brushed (s).
pub const JIGGLE: f32 = 1.5;
/// The newest prints the tufts jiggle by (ground_cover.wgsl `touches`).
pub const TOUCHES: usize = 16;

/// How the ground cover is drawn this frame (`FrameParams::ground_cover`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    /// How much grows (1 the default look).
    pub density: f32,
    /// How far from the camera (m).
    pub distance: f32,
}

/// The look to draw, None when off: the settings' (`on`, `set`), or
/// `AURORA_GROUND_COVER` over them.
pub fn look(on: bool, set: Look) -> Option<Look> {
    static VARIABLE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let variable = VARIABLE.get_or_init(|| std::env::var("AURORA_GROUND_COVER").ok()).as_deref();
    if variable.is_some_and(alternates) {
        let seconds = START.get_or_init(std::time::Instant::now).elapsed().as_secs();
        return (seconds / ALTERNATE_SECS).is_multiple_of(2).then_some(set);
    }
    match forced(variable) {
        None => on.then_some(set),
        Some(None) => None,
        Some(Some((density, distance))) => Some(Look {
            density,
            distance: distance.unwrap_or(set.distance),
        }),
    }
}

/// `AURORA_GROUND_COVER=alt`: on this long, off this long, by turns (s): the
/// switch turned while the viewer runs, without the settings.
const ALTERNATE_SECS: u64 = 10;

fn alternates(v: &str) -> bool {
    v.trim().eq_ignore_ascii_case("alt")
}

/// What `AURORA_GROUND_COVER` says: nothing (unset or empty), off, or on
/// with a density and perhaps a distance (`2,20`).
fn forced(v: Option<&str>) -> Option<Option<(f32, Option<f32>)>> {
    let v = v?.trim();
    if v.is_empty() {
        return None;
    }
    if v == "0" || v.eq_ignore_ascii_case("off") {
        return Some(None);
    }
    let number = |v: &str| v.trim().parse::<f32>().ok().filter(|d| d.is_finite() && *d > 0.0);
    let (density, distance) = v.split_once(',').map_or((v, None), |(a, b)| (a, number(b)));
    Some(Some((
        number(density).map_or(1.0, |d| d.min(4.0)),
        distance.map(|d| d.clamp(*DISTANCES.start(), *DISTANCES.end())),
    )))
}

/// The module of its pipelines: the scene's, whose lighting it takes, and
/// its own shaders. With every optional path (as the stochastic
/// transparency's), so that a path coming on compiles nothing again.
pub(crate) fn shader_source(features: wgpu::Features) -> String {
    format!(
        "{}\n{}",
        crate::renderer::scene_shader_source(features, crate::shader_paths::ShaderPaths::ALL),
        crate::water_shader_source(&["ground_cover.wgsl"], WGSL)
    )
}

/// Its pipelines, for the scene's `samples` (renderer.rs
/// `make_ground_cover_pipes`).
pub(crate) struct Pipes {
    pub samples: u32,
    /// `vs_ground_cover`: the tufts grown from the ground map, writing the
    /// depth.
    pub tufts: wgpu::RenderPipeline,
    /// `fs_ground_map`: the terrain's colour and height from above.
    pub map: wgpu::RenderPipeline,
}

/// ground_cover.wgsl `GroundCoverU`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniform {
    vp: [[f32; 4]; 4],
    grid: [f32; 4],
    /// xy the first cell, z cells a side, w how many `touches`
    origin: [i32; 4],
    /// The prints pressed in the last `JIGGLE` s near the camera: x, y, the
    /// reach of the brush round them (m), their age (s).
    touches: [[f32; 4]; TOUCHES],
}

/// The newest prints within `reach` of `camera`, pressed less than
/// `JIGGLE` s ago, dated by `fallen` (the counter that runs at `SPRING`
/// a second without snow; in snow it runs slower, and they shake longer):
/// x, y, the brush's reach round them, age. `prints` are the viewer's,
/// oldest first (aurora-render `FrameParams::snow_prints`).
pub fn touches(prints: &[[f32; 8]], fallen: f32, camera: Vec3, reach: f32) -> Vec<[f32; 4]> {
    let mut out = Vec::new();
    for p in prints.iter().rev() {
        let age = (fallen - p[5]) / SPRING;
        if age >= JIGGLE {
            break;
        }
        if out.len() == TOUCHES {
            break;
        }
        let at = glam::Vec2::new(p[0], p[1]);
        if at.distance(camera.truncate()) > reach {
            continue;
        }
        // a sole's half length or a body part's, the grass brushed a
        // hand's width beyond it
        let size = p[3].max(0.05) * p[7].abs().max(1.0);
        out.push([p[0], p[1], size + 0.25, age.max(0.0)]);
    }
    out
}

/// A density as the grid takes it: the cells' side (m) and the share of them
/// grown (at most 1). Up to 1, fewer of the usual cells grow; past it the
/// cells close up, as many more to the square metre: on green ground nearly
/// every cell has its tuft already, and better odds alone would add none.
fn cells(density: f32) -> (f32, f32) {
    (SPACING / density.max(1.0).sqrt(), density.min(1.0))
}

/// The grid of cells `spacing` m a side around `camera`: its first cell and
/// how many a side (the cells within `distance` m of it, whole).
pub fn grid(camera: Vec3, distance: f32, spacing: f32) -> ([i32; 2], u32) {
    let side = (distance / spacing).ceil() as i32 + 1;
    let centre = [(camera.x / spacing).floor() as i32, (camera.y / spacing).floor() as i32];
    ([centre[0] - side, centre[1] - side], (side * 2 + 1) as u32)
}

pub(crate) fn layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("ground cover"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 20,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 22,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 21,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    })
}

/// The ground map, its depth and the draw's uniform.
pub struct GroundCover {
    map_view: wgpu::TextureView,
    height_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    uniform: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    /// The view-projection the map was last drawn with, None until it is.
    drawn: Option<Mat4>,
}

impl GroundCover {
    pub fn new(device: &wgpu::Device) -> GroundCover {
        let target = |label, format, usage| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: MAP_PX,
                        height: MAP_PX,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let map_view = target(
            "ground cover map",
            MAP_FORMAT,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
        );
        let height_view = target(
            "ground cover map height",
            HEIGHT_FORMAT,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
        );
        let depth_view = target(
            "ground cover map depth",
            wgpu::TextureFormat::Depth32Float,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        );
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ground cover"),
            size: std::mem::size_of::<Uniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ground cover"),
            layout: &layout(device),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 20,
                    resource: wgpu::BindingResource::TextureView(&map_view),
                },
                wgpu::BindGroupEntry {
                    binding: 21,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 22,
                    resource: wgpu::BindingResource::TextureView(&height_view),
                },
            ],
        });
        GroundCover {
            map_view,
            height_view,
            depth_view,
            uniform,
            bind_group,
            drawn: None,
        }
    }

    /// The map's targets (colour, height) and its depth, to draw it with
    /// `vp` (the shelter map's view-projection this frame).
    pub fn map_targets(&mut self, vp: Mat4) -> [&wgpu::TextureView; 3] {
        self.drawn = Some(vp);
        [&self.map_view, &self.height_view, &self.depth_view]
    }

    /// This frame's uniform: the grid around `camera`, the map as last
    /// drawn. Returns the cells to draw (0: nothing to draw yet).
    pub fn prepare(&mut self, queue: &wgpu::Queue, camera: Vec3, look: Look, touched: &[[f32; 4]]) -> u32 {
        let Some(vp) = self.drawn else {
            return 0;
        };
        let (spacing, share) = cells(look.density);
        let (origin, side) = grid(camera, look.distance, spacing);
        let n = touched.len().min(TOUCHES);
        let mut touches = [[0.0; 4]; TOUCHES];
        touches[..n].copy_from_slice(&touched[..n]);
        let u = Uniform {
            vp: vp.to_cols_array_2d(),
            grid: [spacing, look.distance, share, 1.0],
            origin: [origin[0], origin[1], side as i32, n as i32],
            touches,
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&u));
        side * side
    }

    pub fn bind_group(&self) -> &wgpu::BindGroup {
        &self.bind_group
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_variable_forces_on_off_and_a_density_or_leaves_the_setting() {
        assert_eq!(forced(None), None);
        assert_eq!(forced(Some("")), None);
        assert_eq!(forced(Some("0")), Some(None));
        assert_eq!(forced(Some("off")), Some(None));
        assert_eq!(forced(Some("1")), Some(Some((1.0, None))));
        assert_eq!(forced(Some("0.5")), Some(Some((0.5, None))));
        assert_eq!(forced(Some("9")), Some(Some((4.0, None))));
        assert_eq!(forced(Some("yes")), Some(Some((1.0, None))));
        assert_eq!(forced(Some("2, 20")), Some(Some((2.0, Some(20.0)))));
        assert_eq!(forced(Some("1,500")), Some(Some((1.0, Some(REACH)))));
        assert_eq!(forced(Some("1,no")), Some(Some((1.0, None))));
    }

    /// Off, no driver compiles any of it: the scene's module has none of its
    /// shaders; its own has them, and is valid.
    #[test]
    fn the_shaders_are_a_module_of_their_own() {
        use naga::valid::{Capabilities, ValidationFlags, Validator};
        let features = wgpu::Features::empty();
        let entries = ["fn vs_ground_cover(", "fn fs_ground_cover(", "fn fs_ground_map("];
        let scene = crate::renderer::scene_shader_source(features, crate::shader_paths::ShaderPaths::ALL);
        assert!(!scene.contains("ground_cover"));
        let own = shader_source(features);
        assert!(entries.iter().all(|e| own.contains(e)));
        let module = naga::front::wgsl::parse_str(&own).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&own)));
        Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&own)));
    }

    #[test]
    fn touches_are_the_newest_prints_near_and_dated() {
        let print = |x: f32, fallen: f32| [x, 0.0, 0.0, 0.12, 0.0, fallen, 0.8, 0.4];
        // oldest first: 2 s, 1 s, 0.5 s old (at 24 a second), the last far
        let prints = [print(1.0, 52.0), print(2.0, 76.0), print(3.0, 88.0), print(90.0, 99.0)];
        let t = touches(&prints, 100.0, Vec3::ZERO, 36.0);
        assert_eq!(t.len(), 2);
        assert_eq!(t[0][0], 3.0);
        assert!((t[0][3] - 0.5).abs() < 1e-5);
        assert!((t[1][3] - 1.0).abs() < 1e-5);
        assert!((t[0][2] - 0.37).abs() < 1e-5);
    }

    /// Twice the density is twice the plants, on lush ground too: up to 1
    /// by the share of the cells grown, past it by closer cells.
    #[test]
    fn plants_to_the_square_metre_follow_the_density() {
        let usual = 1.0 / (SPACING * SPACING);
        for density in [0.25, 0.5, 1.0, 1.5, 2.0, 4.0] {
            let (spacing, share) = cells(density);
            assert!(share <= 1.0);
            assert!((share / (spacing * spacing) / usual - density).abs() < 1e-3, "{density}");
        }
        assert_eq!(cells(1.0), (SPACING, 1.0));
    }

    #[test]
    fn grid_covers_the_reach_around_the_camera() {
        let camera = Vec3::new(128.3, 40.9, 22.0);
        // (a shorter distance draws fewer cells)
        assert!(grid(camera, 10.0, SPACING).1 < grid(camera, REACH, SPACING).1 / 3);
        let (origin, side) = grid(camera, REACH, SPACING);
        let lo = origin[0] as f32 * SPACING;
        let hi = (origin[0] + side as i32) as f32 * SPACING;
        assert!(lo <= camera.x - REACH && hi >= camera.x + REACH);
        let lo = origin[1] as f32 * SPACING;
        let hi = (origin[1] + side as i32) as f32 * SPACING;
        assert!(lo <= camera.y - REACH && hi >= camera.y + REACH);
    }
}
