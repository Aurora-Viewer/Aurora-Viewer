//! The lights of a frame past the 64 of its uniform block, up to [`MAX`].
//!
//! The uniform block holds 64 lights and their sets by screen column, row
//! and slice of depth (light_tiles.rs), which every pass walks. A frame with
//! more lights hands the main view all of them in one storage buffer (`light_list`
//! in common.wgsl), its first 64 the uniform's own, in the same order. The
//! shaders read it with the path `LIGHTS_PATH` alone, compiled in while
//! frames use the list ([`used`], shader_paths.rs): with 64 lamps or fewer,
//! none of which stands for several, nothing here is written, bound to a use
//! or compiled. A walk of a fragment reads the first 64 and their sets from
//! the uniform all the same and goes on in the list after them
//! (`light_walk`): read from the list too, they cost a frame with 65 lights
//! 0.6 ms more.
//!
//! The sets are the same as the uniform's, with a bit for every light: no
//! set can be full, and no light is ever left out of one it reaches. 4096
//! bits are 128 words, too many for a fragment to read, so they are kept in
//! blocks of 32 lights ([`Word`]) and each slice of depth names the first
//! and the last block with a light of its own. The list is sorted nearest
//! first, so that range is short: about 9 of 128 blocks for 4096 lights 2 m
//! apart around the camera.
//!
//! A block has a sphere too, so that the ground around a stack of lamps
//! leaves 32 of them out by one test. And it has one light that stands for
//! all of its point lights ([`whole`]), and so has each group of 8 blocks: a
//! fragment is lit by the first 64 lights that reach it one by one, as
//! without the list, and by the groups or blocks after those as one light
//! each ([`most_on_a_fragment`]). Lamps stacked on one spot, all of which
//! reach the same fragments, keep their light, for the cost of 64 lamps and
//! a few groups.
//!
//! Projectors are stored apart, for the lights that are projectors only: a
//! block counts those before it, and a light's place is that count and the
//! projectors below it in its block.
//!
//! The longer list, the 64 lights the other views keep and the frame
//! without projectors that skips their walk come from #3246 (RheaMercury);
//! the walk one word at a time from #7086 (PumpkinSpicePanda).

use crate::light_tiles::{LightSets, Reach, SLICES, TILES, reach, view_forward};
use crate::types::PointLight;
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};

/// Lights a frame can hold (`LIGHT_LIST_MAX` in common.wgsl).
pub const MAX: usize = 4096;

/// Whether a frame of `lights` lights uses the list: with more than the
/// uniform holds, and with lamps `merged` into fewer than that
/// (`FrameParams::lights_merged`). Such a lamp's highlight is held to its own
/// colour in the list alone (`highlight_most` in object.wgsl): without it, 64
/// lamps on one spot shone 64 times as much there as 65 did.
pub fn used(lights: usize, merged: bool) -> bool {
    merged || lights > crate::light_tiles::LIGHTS
}

/// How many of a long list's lights light one fragment one by one, the point
/// lights and the projectors each (`next_listed` in common.wgsl): what the
/// uniform holds, so that lamps stacked on one spot cost little more than
/// they do without the list. The point lights after them light it by whole
/// blocks, the projectors not at all; one whose beam goes past the fragment is
/// half a light in this (`beam_counts` in common.wgsl). AURORA_LIGHT_STOP=<n> for a
/// comparison, 0 for no end (the uniform's 64 are walked to their end in any
/// case); AURORA_LIGHT_REST=0 drops the blocks too: a number below zero.
fn most_on_a_fragment() -> f32 {
    static MOST: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *MOST.get_or_init(|| {
        let asked = std::env::var("AURORA_LIGHT_STOP").ok();
        let most = asked.and_then(|n| n.trim().parse().ok()).unwrap_or(MOST_ON_A_FRAGMENT);
        let dropped = std::env::var("AURORA_LIGHT_REST").is_ok_and(|v| v.trim() == "0");
        most.min(MAX as u32) as f32 * if dropped { -1.0 } else { 1.0 }
    })
}
const MOST_ON_A_FRAGMENT: u32 = crate::light_tiles::LIGHTS as u32;

/// Whether a light with a shadow map (`maps`: the light of each, below 0 for
/// none) is a projector with a size, whose shadow takes its own shader path.
pub(crate) fn softbox_among(lights: &[PointLight], maps: &[i32]) -> bool {
    let with_map = maps.iter().filter_map(|&light| lights.get(usize::try_from(light).ok()?));
    with_map.filter_map(|l| l.projector.as_ref()).any(|p| p.light_radius > 0.0)
}

/// How many of the first lights are the photo mode's (`light_forward.w` in
/// common.wgsl): their `source_id` is past those of the objects (rt_shadows.rs
/// `emitter_key`).
fn placed_first(lights: &[PointLight]) -> usize {
    lights.iter().take_while(|l| l.source_id >= 1 << 24).count()
}

/// Have the main view's fragments walk the list, of `lights`, in place of the
/// uniform's `sets`: how many they are, given back, how many of them light a
/// fragment and how many are the photo mode's go in words of the sets that are
/// free. (Not in `light_projectors.zw`: those are `gbuf_steps`.)
pub(crate) fn read_by(sets: &mut LightSets, lights: &[PointLight]) -> usize {
    let shown = lights.len().min(MAX);
    sets.mode[0] = 2;
    sets.grid[2] = shown as f32;
    sets.grid[3] = most_on_a_fragment();
    sets.forward[3] = placed_first(lights) as f32;
    shown
}

/// Blocks of 32 lights.
const WORDS: usize = MAX / 32;
/// Groups of 8 of them.
const GROUPS: usize = WORDS / 8;

/// The sets of 32 lights of the list: bit `i` for the `i`th of them.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
struct Word {
    columns: [u32; TILES],
    rows: [u32; TILES],
    slices: [u32; SLICES],
    /// Which of them are projectors.
    projectors: u32,
    /// Projectors of the list before these lights.
    projectors_before: u32,
    /// How far from its place the light of these lights stands for them
    /// ([`whole`]); in the first block of a group, the same for the group's.
    whole_from: f32,
    group_from: f32,
}

/// The start of the buffer, `LightList` in common.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
struct Sets {
    /// For each slice of depth: the first block with a light of it and the
    /// one after the last, then the same for the projectors.
    ranges: [[u32; 4]; SLICES],
    /// For each block: a sphere that holds all its lights reach, its centre
    /// and its radius.
    within: [[f32; 4]; WORDS],
    words: [Word; WORDS],
}

/// A light as the shaders read it (`Light` in common.wgsl).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct LightU {
    pub pos_radius: [f32; 4],
    pub color_falloff: [f32; 4],
}

impl LightU {
    pub(crate) fn new(l: &PointLight) -> LightU {
        LightU {
            pos_radius: l.position.extend(l.radius).to_array(),
            color_falloff: l.color.extend(l.falloff).to_array(),
        }
    }
}

/// A projector as the shaders read it (`ProjectorLight` in common.wgsl).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct ProjectorU {
    pub matrix: [[f32; 4]; 4],
    /// Apex of the frustum, focus.
    pub origin: [f32; 4],
    /// Direction, depth of the frustum.
    pub dir: [f32; 4],
    /// Near distance, ambiance, the light's radius (0: no size).
    pub params: [f32; 4],
    /// x: its texture's slot; y: its shadow map's plus one, 0 without.
    pub tex: [u32; 4],
}

impl ProjectorU {
    pub(crate) fn new(p: &crate::types::Projector) -> ProjectorU {
        ProjectorU {
            matrix: p.matrix.to_cols_array_2d(),
            origin: p.origin.extend(p.focus).to_array(),
            dir: p.direction.extend(p.range).to_array(),
            params: [p.near, p.ambiance, p.light_radius, 0.0],
            tex: [p.texture, 0, 0, 0],
        }
    }
}

/// For each light, the part of its colour that its strongest lamp gives: 1 but
/// for one that stands for several (`strongest_of` in object.wgsl).
const STRONGEST_AT: u64 = std::mem::size_of::<Sets>() as u64;
/// Where the lights start, and their projectors: plain arrays in the list's
/// order. Each can be bound alone, without the sets, by a pass that reads a
/// light by its place in the list (256: the largest alignment a device asks).
/// The lights of the blocks follow those of the list in one array: a walk
/// gives either by its place.
const LIGHTS_AT: u64 = STRONGEST_AT + (MAX * std::mem::size_of::<f32>()) as u64;
const WHOLES_AT: u64 = LIGHTS_AT + (MAX * std::mem::size_of::<LightU>()) as u64;
const PROJECTORS_AT: u64 = WHOLES_AT + ((WORDS + GROUPS) * std::mem::size_of::<LightU>()) as u64;
const _: () = assert!(LIGHTS_AT.is_multiple_of(256) && PROJECTORS_AT.is_multiple_of(256));
/// The whole buffer, every light a projector: 0.7 MB.
const BYTES: u64 = PROJECTORS_AT + (MAX * std::mem::size_of::<ProjectorU>()) as u64;

/// The long list of a frame, made on the render thread, and its buffer.
pub(crate) struct LightList {
    pub buffer: wgpu::Buffer,
    sets: Box<Sets>,
    strongest: Vec<f32>,
    lights: Vec<LightU>,
    /// For each block, the light that stands for it, then for each group.
    wholes: Vec<LightU>,
    projectors: Vec<ProjectorU>,
}

/// The camera a list is made for: its matrices, the eye the shaders measure
/// depths from and the screen's size in pixels.
pub(crate) struct Camera {
    pub view: Mat4,
    pub proj: Mat4,
    pub eye: Vec3,
    pub size: [u32; 2],
}

impl LightList {
    pub(crate) fn new(device: &wgpu::Device) -> LightList {
        LightList {
            buffer: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("light list"),
                size: BYTES,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            sets: bytemuck::zeroed_box(),
            strongest: Vec::new(),
            lights: Vec::new(),
            wholes: Vec::new(),
            projectors: Vec::new(),
        }
    }

    /// Includes projectors beyond the frame uniform's two masks.
    pub(crate) fn has_projectors(&self) -> bool {
        !self.projectors.is_empty()
    }

    /// Write `lights` ([`MAX`] at most) for the frame, those of `merged` with
    /// their strongest lamp (`FrameParams::lights_merged`). `tiles` off puts every
    /// light in every set (AURORA_LIGHT_TILES=0). `shadow_maps`: light and
    /// map of the projectors that have one.
    pub(crate) fn write(
        &mut self,
        queue: &wgpu::Queue,
        camera: &Camera,
        lights: &[PointLight],
        merged: &[(u32, f32)],
        tiles: bool,
        shadow_maps: impl Iterator<Item = (usize, u32)>,
    ) {
        let lights = &lights[..lights.len().min(MAX)];
        let words = fill(&mut self.sets, camera, lights, tiles);
        self.lights.clear();
        self.lights.extend(lights.iter().map(LightU::new));
        self.strongest.clear();
        self.strongest.resize(lights.len(), 1.0);
        for &(light, part) in merged {
            if let Some(strongest) = self.strongest.get_mut(light as usize) {
                *strongest = part;
            }
        }
        self.wholes.clear();
        for (block, word) in lights.chunks(32).zip(&mut self.sets.words) {
            let (light, from) = whole(block, BLOCK_SPREAD);
            word.whole_from = from;
            self.wholes.push(light);
        }
        self.wholes.resize(WORDS, LightU::zeroed());
        let per_group = WORDS / GROUPS;
        for (group, words) in lights.chunks(32 * per_group).zip(self.sets.words.chunks_mut(per_group)) {
            let (light, from) = whole(group, GROUP_SPREAD);
            words[0].group_from = from;
            self.wholes.push(light);
        }
        self.projectors.clear();
        self.projectors
            .extend(lights.iter().filter_map(|l| l.projector.as_ref()).map(ProjectorU::new));
        for (light, map) in shadow_maps {
            if let Some(p) = self.sets.projector_of(light).and_then(|at| self.projectors.get_mut(at)) {
                p.tex[1] = map + 1;
            }
        }
        // (the blocks in use only, at the start of the sets)
        let used = std::mem::offset_of!(Sets, words) + words * std::mem::size_of::<Word>();
        queue.write_buffer(&self.buffer, 0, &bytemuck::bytes_of(&*self.sets)[..used]);
        queue.write_buffer(&self.buffer, STRONGEST_AT, bytemuck::cast_slice(&self.strongest));
        queue.write_buffer(&self.buffer, LIGHTS_AT, bytemuck::cast_slice(&self.lights));
        queue.write_buffer(&self.buffer, WHOLES_AT, bytemuck::cast_slice(&self.wholes));
        if !self.projectors.is_empty() {
            queue.write_buffer(&self.buffer, PROJECTORS_AT, bytemuck::cast_slice(&self.projectors));
        }
    }
}

impl Sets {
    /// Where the projector of light `i` is stored; None for a point light
    /// (`light_projector_at` in common.wgsl).
    fn projector_of(&self, i: usize) -> Option<usize> {
        let word = self.words.get(i / 32)?;
        let bit = 1u32 << (i % 32);
        (word.projectors & bit != 0).then(|| (word.projectors_before + (word.projectors & (bit - 1)).count_ones()) as usize)
    }
}

/// The sphere of a block: all that its lights reach, a centimetre more for
/// the rounding of the shaders' own test.
fn within(lights: &[PointLight]) -> [f32; 4] {
    let (low, high) = lights.iter().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), l| {
        (low.min(l.position), high.max(l.position))
    });
    let centre = low.midpoint(high);
    let far = lights.iter().map(|l| l.position.distance(centre) + l.radius).fold(0.0, f32::max);
    centre.extend(far + 0.01).to_array()
}

/// Where one light stands for a block or a group of them, as a part of the
/// lamps' reach: the furthest a lamp may stand from their middle. A group's
/// is less: more of the light goes wrong at once.
const BLOCK_SPREAD: f32 = 1.0 / 3.0;
const GROUP_SPREAD: f32 = 1.0 / 6.0;
/// How many times that far a fragment has to be from the middle.
const WHOLE_FROM: f32 = 1.5;
/// Further than any fragment: no light stands for these.
const NOWHERE: f32 = 1e9;

/// One light for the point lights among `lights`: their colours added up, at
/// their middle, with their mean reach, each counted by its colour. A lamp's
/// falloff dims it by the same part wherever it lights (`ll_light_atten` in
/// common.wgsl: `(1 - d) / (1 + falloff)`, squared), so its colour is dimmed by
/// that here and the one light has none: a mean falloff left a fifth of the
/// light out where a soft lamp stood beside a hard one. Also how far from there
/// it lights as they do: [`NOWHERE`] unless they stand within `spread` of their
/// reach and have much the same one. A nearer fragment walks the blocks of the
/// group, or the lights themselves.
fn whole(lights: &[PointLight], spread: f32) -> (LightU, f32) {
    let points = || lights.iter().filter(|l| l.projector.is_none());
    let given = |l: &PointLight| l.color / (1.0 + l.falloff.max(0.0)).powi(2);
    let weight = |l: &PointLight| given(l).element_sum().max(1e-6);
    let all = points().map(weight).sum::<f32>().max(1e-6);
    let mean = |of: &dyn Fn(&PointLight) -> f32| points().map(|l| of(l) * weight(l)).sum::<f32>() / all;
    let position = points().map(|l| l.position * weight(l)).sum::<Vec3>() / all;
    let radius = mean(&|l| l.radius);
    let far = |l: &PointLight| l.position.distance(position);
    let together = points().all(|l| far(l) < l.radius * spread && (l.radius / radius - 1.0).abs() < 0.25);
    let light = LightU {
        pos_radius: position.extend(radius).to_array(),
        color_falloff: points().map(given).sum::<Vec3>().extend(0.0).to_array(),
    };
    let from = points().map(far).fold(0.0, f32::max) * WHOLE_FROM;
    (light, if together { from } else { NOWHERE })
}

/// The sets of `lights`; how many blocks they take. The blocks after those
/// keep what they held: no range names them.
fn fill(sets: &mut Sets, camera: &Camera, lights: &[PointLight], tiles: bool) -> usize {
    let size = camera.size.map(|s| s.max(1) as f32);
    let forward = view_forward(camera.view);
    let whole = Reach {
        x: [0, TILES - 1],
        y: [0, TILES - 1],
        z: [0, SLICES - 1],
    };
    let mut before = 0;
    let words = lights.len().div_ceil(32);
    for ((word, sphere), lights) in sets.words.iter_mut().zip(&mut sets.within).zip(lights.chunks(32)) {
        *sphere = within(lights);
        *word = Zeroable::zeroed();
        word.projectors_before = before;
        for (i, light) in lights.iter().enumerate() {
            let bit = 1u32 << i;
            if light.projector.is_some() {
                word.projectors |= bit;
                before += 1;
            }
            let found = if tiles {
                reach(camera.view, camera.proj, camera.eye, forward, size, light.position, light.radius)
            } else {
                Some(whole)
            };
            let Some(reach) = found else {
                continue;
            };
            for (sets, [from, to]) in [
                (&mut word.columns[..], reach.x),
                (&mut word.rows[..], reach.y),
                (&mut word.slices[..], reach.z),
            ] {
                for set in &mut sets[from..=to] {
                    *set |= bit;
                }
            }
        }
    }
    let used = &sets.words[..words];
    for (z, range) in sets.ranges.iter_mut().enumerate() {
        let span = |held: &dyn Fn(&Word) -> bool| match used.iter().position(held) {
            Some(first) => [first as u32, used.iter().rposition(held).map_or(0, |last| last as u32 + 1)],
            None => [0, 0],
        };
        let [first, end] = span(&|w| w.slices[z] != 0);
        let [spot_first, spot_end] = span(&|w| w.slices[z] & w.projectors != 0);
        *range = [first, end, spot_first, spot_end];
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::light_tiles::slice_of;

    const SIZE: [u32; 2] = [1280, 720];

    fn camera(eye: Vec3) -> Camera {
        Camera {
            view: glam::camera::rh::view::look_at_mat4(eye, eye + Vec3::new(1.0, 0.0, -0.1), Vec3::Z),
            proj: glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, SIZE[0] as f32 / SIZE[1] as f32, 0.1),
            eye,
            size: SIZE,
        }
    }

    fn light(position: Vec3, radius: f32, spot: bool) -> PointLight {
        PointLight {
            position,
            radius,
            color: Vec3::ONE,
            falloff: 0.5,
            projector: spot.then_some(crate::types::Projector {
                matrix: Mat4::IDENTITY,
                origin: position,
                direction: Vec3::NEG_Z,
                up: Vec3::Y,
                near: 0.1,
                range: radius,
                focus: 0.0,
                ambiance: 0.0,
                texture: 0,
                shadow_matrix: Mat4::IDENTITY,
                light_radius: 0.0,
            }),
            source_radius: 0.0,
            source_id: 0,
        }
    }

    /// `n` lights around `eye`, nearest first, one in five a projector.
    fn lights(n: usize, eye: Vec3, mut seed: u32) -> Vec<PointLight> {
        let mut rnd = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1 << 24) as f32
        };
        let mut list: Vec<PointLight> = (0..n)
            .map(|i| {
                let p = eye + Vec3::new(rnd() * 160.0 - 80.0, rnd() * 160.0 - 80.0, rnd() * 12.0 - 6.0);
                light(p, 0.5 + rnd() * rnd() * 25.0, i % 5 == 3)
            })
            .collect();
        list.sort_by(|a, b| {
            let d = |l: &PointLight| (l.position.distance(eye) - l.radius).max(0.0);
            d(a).total_cmp(&d(b))
        });
        list
    }

    fn sets_of(camera: &Camera, lights: &[PointLight]) -> Box<Sets> {
        let mut sets: Box<Sets> = bytemuck::zeroed_box();
        // (what an earlier, longer list left behind must not be read)
        sets.words.fill(Word {
            columns: [u32::MAX; TILES],
            rows: [u32::MAX; TILES],
            slices: [u32::MAX; SLICES],
            projectors: u32::MAX,
            projectors_before: 9,
            whole_from: 0.0,
            group_from: 0.0,
        });
        fill(&mut sets, camera, lights, true);
        sets
    }

    /// The lights a fragment walks, in the order the shaders walk them
    /// (`next_listed` in common.wgsl): the point lights, or the projectors.
    fn walk(sets: &Sets, x: f32, y: f32, depth: f32, spots: bool) -> (Vec<usize>, usize) {
        let tile = |px: f32, size: u32| ((px * TILES as f32 / size as f32) as usize).min(TILES - 1);
        let (cx, cy, cz) = (tile(x, SIZE[0]), tile(y, SIZE[1]), slice_of(depth));
        let range = sets.ranges[cz];
        let (first, end) = if spots { (range[2], range[3]) } else { (range[0], range[1]) };
        let mut found = Vec::new();
        for k in first..end {
            let w = &sets.words[k as usize];
            let mut bits = w.columns[cx] & w.rows[cy] & w.slices[cz];
            bits &= if spots { w.projectors } else { !w.projectors };
            while bits != 0 {
                found.push(k as usize * 32 + bits.trailing_zeros() as usize);
                bits &= bits - 1;
            }
        }
        (found, end.saturating_sub(first) as usize)
    }

    /// Points seen by the camera: their pixel, their depth and their place.
    fn points(camera: &Camera, seed: u32) -> impl Iterator<Item = (f32, f32, f32, Vec3)> {
        let forward = view_forward(camera.view);
        let (inverse, eye) = ((camera.proj * camera.view).inverse(), camera.eye);
        let mut seed = seed;
        let mut rnd = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1 << 24) as f32
        };
        (0..400).map(move |_| {
            let (x, y) = ((rnd() * SIZE[0] as f32).floor() + 0.5, (rnd() * SIZE[1] as f32).floor() + 0.5);
            let ndc = Vec3::new(x / SIZE[0] as f32 * 2.0 - 1.0, 1.0 - y / SIZE[1] as f32 * 2.0, 0.5);
            let ray = (inverse.project_point3(ndc) - eye).normalize();
            let p = eye + ray * (0.05 + rnd() * rnd() * 120.0);
            (x, y, forward.dot(p - eye), p)
        })
    }

    #[test]
    fn a_fragment_finds_every_light_that_reaches_it() {
        for (n, seed) in [(65, 1), (257, 2), (1000, 3), (4096, 4)] {
            let camera = camera(Vec3::new(120.0, 90.0, 25.0));
            let list = lights(n, camera.eye, seed);
            let sets = sets_of(&camera, &list);
            for (x, y, depth, p) in points(&camera, seed + 100) {
                for spots in [false, true] {
                    let (found, _) = walk(&sets, x, y, depth, spots);
                    assert!(found.is_sorted(), "walked in the list's order");
                    for (i, l) in list.iter().enumerate().filter(|(_, l)| l.projector.is_some() == spots) {
                        let reached = l.position.distance(p) < l.radius;
                        let [cx, cy, cz, r] = sets.within[i / 32];
                        let block = Vec3::new(cx, cy, cz).distance(p) < r;
                        assert!(
                            !reached || (block && found.contains(&i)),
                            "{n} lights: light {i} is missing at {x},{y}, {depth} m"
                        );
                    }
                }
            }
        }
    }

    /// More lights on one spot than any fixed cluster would hold: none is
    /// left out, the nearest first.
    #[test]
    fn thousands_of_lights_at_one_spot_are_all_found() {
        let camera = camera(Vec3::new(120.0, 90.0, 25.0));
        let spot = camera.eye + Vec3::new(6.0, 0.0, -0.6);
        let list: Vec<PointLight> = (0..MAX)
            .map(|i| light(spot + Vec3::new(0.0, (i % 64) as f32 * 0.01, (i / 64) as f32 * 0.01), 4.5, false))
            .collect();
        let sets = sets_of(&camera, &list);
        let (found, words) = walk(&sets, SIZE[0] as f32 * 0.5, SIZE[1] as f32 * 0.5, 6.0, false);
        assert_eq!((found.len(), words), (MAX, WORDS));
        // (and the ground out of their reach tests no lamp of any block)
        let far = spot + Vec3::new(0.0, 6.0, 0.0);
        assert!(sets.within.iter().all(|&[x, y, z, r]| Vec3::new(x, y, z).distance(far) > r));
    }

    /// The uniform's 64 lights are walked the same through the long list.
    #[test]
    fn the_first_lights_are_walked_as_without_the_list() {
        let camera = camera(Vec3::new(120.0, 90.0, 25.0));
        let list = lights(700, camera.eye, 7);
        let short = crate::light_tiles::bin(camera.view, camera.proj, camera.eye, SIZE, &list);
        let sets = sets_of(&camera, &list);
        for (x, y, depth, _) in points(&camera, 8) {
            let mut found = walk(&sets, x, y, depth, false).0;
            found.extend(walk(&sets, x, y, depth, true).0);
            let first = found.iter().filter(|&&i| i < 64).fold(0u64, |set, i| set | 1 << i);
            assert_eq!(first, short.at(x, y, depth));
        }
    }

    /// Where the light of a block takes over from its lamps, the shaders'
    /// `whole_light` makes it as bright as they are together, all around
    /// them, within a twentieth: undimmed it is a sixth brighter.
    #[test]
    fn a_block_is_as_bright_as_its_lamps_where_it_takes_over_gpu() {
        use crate::blend_tests::{evaluate, shader_function};
        // (spread evenly in a ball of 1 m)
        let lamps: Vec<_> = (0..32)
            .map(|i| {
                let (turn, z) = (i as f32 * 2.399_963, (i as f32 + 0.5) / 16.0 - 1.0);
                let out = (((i * 13 % 32) as f32 + 0.5) / 32.0).cbrt();
                let flat = (1.0 - z * z).sqrt();
                light(Vec3::new(flat * turn.cos(), flat * turn.sin(), z) * out, 5.0, false)
            })
            .collect();
        let (one, near) = whole(&lamps, BLOCK_SPREAD);
        assert!(near < 2.0, "{near}");
        let common = crate::common_wgsl().replace("\r\n", "\n");
        let mut dim = shader_function(&common, "whole_light", &["LIGHT_LIST_MAX"]);
        for (read, stand_in) in [
            ("light_list.lights[LIGHT_LIST_MAX + i]", "Light(LAMP, vec4<f32>(1.0))"),
            ("light_list.words[i & 127u].whole_from", "NEAR"),
            ("light_list.words[(i & 15u) << 3u].group_from", "0.0"),
        ] {
            assert!(dim.contains(read), "{read}");
            dim = dim.replace(read, stand_in);
        }
        let [x, y, z, r] = one.pos_radius;
        let source = format!(
            "struct Light {{ pos_radius: vec4<f32>, color_falloff: vec4<f32> }}
const LAMP = vec4<f32>({x:?}, {y:?}, {z:?}, {r:?});
const NEAR = {near:?};
var<private> listed_point: vec3<f32>;
{dim}
fn rule(v: vec4<f32>) -> f32 {{ listed_point = v.xyz; return whole_light(0u).color_falloff.x; }}"
        );
        let middle = Vec3::new(x, y, z);
        let ways: Vec<Vec3> = (0..27)
            .map(|i| Vec3::new((i % 3) as f32, (i / 3 % 3) as f32, (i / 9) as f32) - Vec3::ONE)
            .filter(|w| *w != Vec3::ZERO)
            .map(Vec3::normalize)
            .collect();
        // a surface that faces the middle, lit by a lamp at `at`
        let lit = |point: Vec3, way: Vec3, at: Vec3| {
            let to = at - point;
            let d = to.length();
            let part = (1.0 - d / 5.0).max(0.0);
            part * part * (to.dot(-way) / d).max(0.0)
        };
        let points: Vec<Vec3> = ways.iter().map(|w| middle + *w * near).collect();
        let Some(dimmed) = evaluate(&source, &points.iter().map(|p| p.extend(0.0).to_array()).collect::<Vec<_>>()) else {
            return;
        };
        let (mut lamp_by_lamp, mut as_one, mut undimmed) = (0.0, 0.0, 0.0);
        for ((point, way), dimmed) in points.iter().zip(&ways).zip(dimmed) {
            lamp_by_lamp += lamps.iter().map(|l| lit(*point, *way, l.position)).sum::<f32>();
            as_one += lit(*point, *way, middle) * 32.0 * dimmed;
            undimmed += lit(*point, *way, middle) * 32.0;
        }
        assert!((as_one / lamp_by_lamp - 1.0).abs() < 0.05, "{}", as_one / lamp_by_lamp);
        assert!(undimmed / lamp_by_lamp > 1.15, "{}", undimmed / lamp_by_lamp);
    }

    /// The shaders' `LightWalk`.
    fn walk_struct(common: &str) -> &str {
        let at = common.find("struct LightWalk {").expect("the walk's struct");
        &common[at..at + common[at..].find("\n};\n").expect("its end") + 4]
    }

    /// The production walk (`next_listed` in common.wgsl) gives a fragment
    /// the lights one by one until as many as the frame allows have reached
    /// it, counting those its loop says do, and the rest of its point lights
    /// by whole blocks. It gives all of them where they are fewer or no end
    /// is asked. A block whose sphere the fragment is out of is not walked.
    #[test]
    fn a_fragment_takes_the_first_lights_that_reach_it_gpu() {
        use crate::blend_tests::{evaluate, shader_function};
        let common = crate::common_wgsl().replace("\r\n", "\n");
        let mut source = String::from(
            "struct Frame { light_mode: vec4<u32>, light_grid: vec4<f32> }
struct Word { projectors: u32 }
struct List { words: array<Word, 128> }
var<private> frame: Frame;
var<private> light_list: List;
var<private> listed_point: vec3<f32> = vec3<f32>(1.0, 2.0, 3.0);
// (every fourth block is out of reach, from the second: that one's lamps are
// the uniform's, given all the same)
fn within_at(k: u32) -> vec4<f32> {
    return vec4<f32>(1.0, 6.0, 3.0, select(5.0, 4.0, k % 4u == 1u));
}
// (the fragment is too near for every eighth block, from the third, and for
// the groups but every fourth)
fn whole_far(k: u32) -> bool { return k % 8u != 2u; }
fn group_far(k: u32) -> bool { return k % 32u == 24u; }
const LIGHTS_PATH: bool = true;
fn lights_listed() -> bool { return true; }
// (every light in every set)
fn listed_word(k: u32, cell: vec3<u32>) -> u32 { return 0xffffffffu; }
",
        );
        let constants = ["LIGHT_LIST_MAX", "WALK_FIRST", "WALK_END_SHIFT", "WALK_PROJECTORS", "WALK_REACHED"];
        source += walk_struct(&common);
        // (functions for the spheres and the lights, not kilobytes of them
        // in every thread)
        let mut walk = shader_function(&common, "next_listed", &constants);
        walk += &shader_function(&common, "next_whole", &[]);
        for (read, stand_in) in [
            ("light_list.within[k]", "within_at(k)"),
            (
                "distance(light_list.lights[whole].pos_radius.xyz, listed_point) >= light_list.words[k].whole_from",
                "whole_far(k)",
            ),
            (
                "distance(light_list.lights[group].pos_radius.xyz, listed_point) >= light_list.words[k].group_from",
                "group_far(k)",
            ),
        ] {
            assert!(walk.contains(read), "{read}");
            walk = walk.replace(read, stand_in);
        }
        source += &walk;
        for name in ["next_light", "projector_walk", "first_lights", "walk_first"] {
            source += &shader_function(&common, name, &[]);
        }
        // v: words of 32 lights, the end (under 0: and nothing after it),
        // one light in how many reaches the fragment, 1 for the projectors
        // (one light in four), 2 for the first point lights only, 3 for those
        // among all of them (`walk_first`, a loop of colours and highlights)
        source += "
fn rule(v: vec4<f32>) -> f32 {
    frame.light_grid.w = v.y;
    for (var k = 0u; k < 128u; k++) { light_list.words[k].projectors = 0x11111111u; }
    let words = 2u | (u32(v.x) << WALK_END_SHIFT);
    let uniforms = vec2<u32>(0xffffffffu, select(0u, 0xffffffffu, v.x > 1.0));
    var walk: LightWalk;
    walk.held = uniforms & vec2<u32>(0xeeeeeeeeu);
    walk.projectors = uniforms & vec2<u32>(0x11111111u);
    walk.words = words;
    walk.spots = words;
    if (v.w == 1.0) { walk = projector_walk(walk); }
    if (v.w == 2.0) { first_lights(&walk); }
    var lit = 0u;
    var blocks = 0u;
    var groups = 0u;
    var next = 0u;
    for (var step = 0u; step < 4096u; step++) {
        let given = next_light(&walk);
        if (given < 0) { break; }
        let i = u32(given);
        // (each in the list's order, once, and none out of reach)
        if (i >= LIGHT_LIST_MAX + 128u) {
            let first = (i - LIGHT_LIST_MAX - 128u) * 256u;
            if (first < next) { return -5.0; }
            next = first + 256u;
            walk.at += 1u;
            if (walk_first(walk, given)) { return -6.0; }
            groups++;
            continue;
        }
        let block = select(i >> 5u, i - LIGHT_LIST_MAX, i >= LIGHT_LIST_MAX);
        if (block == 1u) { continue; }
        if (block % 4u == 1u) { return -1.0; }
        if (i >= LIGHT_LIST_MAX) {
            if (block * 32u < next) { return -2.0; }
            next = block * 32u + 32u;
            walk.at += 1u;
            if (walk_first(walk, given)) { return -6.0; }
            blocks++;
            continue;
        }
        if (i < next) { return -3.0; }
        next = i + 1u;
        if ((light_list.words[block].projectors >> (i & 31u) & 1u) != u32(v.w == 1.0)) { return -4.0; }
        // (as each lighting loop does)
        if (i / 4u % u32(v.z) == 0u) {
            walk.at += 1u;
            lit += select(1u, 0u, v.w == 3.0 && !walk_first(walk, given));
        }
    }
    return f32(lit) * 10000.0 + f32(blocks) * 100.0 + f32(groups);
}";
        let cases = [
            // 4096 on one spot: 64 of them, the rest by blocks
            ([128.0, 64.0, 1.0, 0.0], (336, 58, 4)),
            // (and not at all where the rest is dropped, for projectors, or
            // where the first are asked)
            ([128.0, 64.0, 1.0, 2.0], (64, 0, 0)),
            ([1.0, 64.0, 1.0, 2.0], (24, 0, 0)),
            ([128.0, -64.0, 1.0, 0.0], (64, 0, 0)),
            ([128.0, 64.0, 1.0, 1.0], (64, 0, 0)),
            ([128.0, 32.0, 1.0, 0.0], (216, 59, 4)),
            // one lamp in ten reaches: walked on to the 64th that does
            ([128.0, 64.0, 10.0, 0.0], (84, 43, 3)),
            ([128.0, 64.0, 10.0, 1.0], (64, 0, 0)),
            // fewer than the end, just as many, and no end
            ([2.0, 64.0, 1.0, 0.0], (24, 0, 0)),
            ([11.0, 64.0, 1.0, 1.0], (64, 0, 0)),
            ([32.0, 0.0, 2.0, 0.0], (288, 0, 0)),
            // the first ones, in a walk of their own and in that of all
            ([128.0, 64.0, 1.0, 3.0], (64, 58, 4)),
            ([1.0, 64.0, 1.0, 3.0], (24, 0, 0)),
            ([128.0, 64.0, 10.0, 2.0], (64, 0, 0)),
            ([128.0, 64.0, 10.0, 3.0], (64, 43, 3)),
            ([128.0, 32.0, 1.0, 2.0], (32, 0, 0)),
            ([128.0, 32.0, 1.0, 3.0], (32, 59, 4)),
            ([32.0, 0.0, 2.0, 2.0], (288, 0, 0)),
            ([32.0, 0.0, 2.0, 3.0], (288, 0, 0)),
        ];
        let Some(results) = evaluate(&source, &cases.map(|(v, _)| v)) else {
            return;
        };
        for ((v, (lit, blocks, groups)), result) in cases.iter().zip(results) {
            assert_eq!(result, (lit * 10_000 + blocks * 100 + groups) as f32, "{v:?}");
        }
    }

    /// A lamp that stands for several at one spot may shine as they do; a studio
    /// light, first in the list, is held to 1 however bright it is.
    #[test]
    fn only_a_lamp_that_stands_for_several_shines_over_one_gpu() {
        use crate::blend_tests::{evaluate, shader_function};
        let near = |source_id: u32| PointLight {
            source_id,
            ..light(Vec3::ZERO, 1.0, false)
        };
        let list = [near(1 << 24), near((1 << 24) + 3), near(7), near(1 << 24)];
        let placed = placed_first(&list);
        assert_eq!(placed, 2, "those at the start alone");
        assert_eq!(placed_first(&list[2..]), 0);
        let object = crate::object_wgsl().replace("\r\n", "\n");
        let mut source = format!(
            "struct Frame {{ light_forward: vec4<f32> }}
var<private> frame: Frame;
const LIGHTS_PATH: bool = true;
fn lights_listed() -> bool {{ return true; }}
fn rule(v: vec4<f32>) -> f32 {{
    frame.light_forward.w = {placed}.0;
    return highlight_most(i32(v.x), v.yzw * 3.25);
}}
"
        );
        source += &shader_function(&object, "highlight_most", &[]);
        // (the light, its colour in lamps; the most it may add)
        let cases = [
            ([0.0, 4.0, 1.0, 0.5], 1.0),
            ([1.0, 4.0, 1.0, 0.5], 1.0),
            // (one that takes light away: held above nothing, it gives none)
            ([1.0, -4.0, -4.0, -4.0], 1.0),
            ([2.0, 0.5, 4.0, 1.0], 4.0),
            ([2.0, 0.5, 0.25, 0.75], 1.0),
            ([100.0, 1.0, 2.0, 8.0], 8.0),
        ];
        let Some(results) = evaluate(&source, &cases.map(|(v, _)| v)) else {
            return;
        };
        for ((v, most), result) in cases.iter().zip(results) {
            assert!((result - most).abs() < 1e-4, "{v:?}: {result}");
        }
    }

    /// Lamps made one of can leave the list with 64 lights or fewer: all of
    /// them are the uniform's, and no walk reads a block after those.
    #[test]
    fn a_short_list_has_no_block_past_the_uniforms() {
        let camera = camera(Vec3::ZERO);
        for n in [20, 33, 64] {
            let sets = sets_of(&camera, &lights(n, camera.eye, 5));
            assert!(sets.ranges.iter().flatten().all(|&block| block <= 2), "{n}");
            assert!(sets.ranges.iter().any(|range| range[1] > 0), "{n}: in view");
        }
    }

    /// 64 lamps on one spot are drawn each apart, 65 as one lamp of all their
    /// colours (scene/lights.rs `merge`): the 65th never dims the highlight
    /// they leave together.
    #[test]
    fn one_lamp_more_on_a_spot_never_dims_its_highlight_gpu() {
        use crate::blend_tests::{evaluate, shader_function};
        let object = crate::object_wgsl().replace("\r\n", "\n");
        let source = "struct Frame { light_forward: vec4<f32> }
var<private> frame: Frame;
var<private> listed: bool;
const LIGHTS_PATH: bool = true;
fn lights_listed() -> bool { return listed; }
// v: whether the list is used, the lights drawn, the lamps in each
fn rule(v: vec4<f32>) -> f32 {
    listed = v.x > 0.5;
    return v.y * highlight_most(0, vec3<f32>(v.z * 3.25));
}
"
        .to_owned()
            + &shader_function(&object, "highlight_most", &[]);
        let drawn = |lights: usize, merged: bool, lamps: f32| [f32::from(u8::from(used(lights, merged))), lights as f32, lamps, 0.0];
        let Some(most) = evaluate(&source, &[drawn(64, false, 1.0), drawn(1, true, 65.0)]) else {
            return;
        };
        assert!((most[0] - 64.0).abs() < 1e-3 && (most[1] - 65.0).abs() < 1e-3, "{most:?}");
    }

    /// Lamps of one hue at one spot, drawn each apart or as one light, make a
    /// see-through face as opaque and as bright: their glares are not a sum
    /// (`add_light_glare`), so the one light has the part of its strongest lamp.
    #[test]
    fn one_light_for_several_glares_as_they_do_gpu() {
        use crate::blend_tests::{evaluate, shader_function};
        let object = crate::object_wgsl().replace("\r\n", "\n");
        let mut source = "struct Frame { light_forward: vec4<f32>, light_mode: vec4<u32> }
struct List { strongest: array<f32, 2> }
var<private> frame: Frame;
var<private> light_list: List;
var<private> listed: bool;
var<private> legacy_glare: f32;
const LIGHTS_PATH: bool = true;
fn lights_listed() -> bool { return listed; }
fn legacy_glare_on() -> bool { return true; }
fn not_finite(x: f32) -> bool { return false; }
fn shine(i: i32, color: vec3<f32>, lit: f32) -> vec3<f32> {
    let sc = clamp(color * lit, vec3<f32>(0.0), vec3<f32>(highlight_most(i, color * 3.25)));
    add_light_glare(sc, strongest_of(i));
    return sc;
}
// v: the lamps after the strongest, their part of its colour, the part of the
// light that the face throws back, the glare before; the hue is `hue`
fn apart(v: vec4<f32>, hue: vec3<f32>, one: bool) -> vec2<f32> {
    listed = one;
    legacy_glare = v.w;
    var sum = vec3<f32>(0.0);
    if (one) {
        light_list.strongest[1] = 1.0 / (1.0 + v.x * v.y);
        sum = shine(1, hue * (1.0 + v.x * v.y), v.z);
    } else {
        sum = shine(1, hue, v.z);
        for (var k = 0; k < i32(v.x); k++) { sum += shine(1, hue * v.y, v.z); }
    }
    return vec2<f32>(sum.x + sum.y + sum.z, legacy_glare_alpha(0.0));
}
fn rule(v: vec4<f32>) -> f32 {
    var worst = 0.0;
    for (var h = 0; h < 3; h++) {
        let hue = array(vec3<f32>(1.0), vec3<f32>(1.0, 0.5, 0.1), vec3<f32>(0.2, 0.4, 1.0))[h];
        let off = abs(apart(v, hue, true) - apart(v, hue, false));
        worst = max(worst, max(off.x, off.y));
    }
    return worst;
}
"
        .to_owned();
        for name in ["highlight_most", "strongest_of", "add_light_glare", "legacy_glare_alpha"] {
            source += &shader_function(&object, name, &[]);
        }
        let cases = [
            // two lamps of 0.1: an alpha of 0.3, where one of 0.2 alone has 0.4
            [1.0, 1.0, 0.1, 0.0],
            [9.0, 1.0, 0.02, 0.0],
            [3.0, 0.25, 0.1, 0.0],
            [4.0, 1.0, 0.05, 0.12],
            [64.0, 1.0, 0.004, 0.0],
            [1.0, 1.0, 0.9, 0.0],
        ];
        let Some(results) = evaluate(&source, &cases) else {
            return;
        };
        for (case, off) in cases.iter().zip(results) {
            assert!(off < 1e-4, "{case:?}: {off}");
        }
    }

    /// A projector counts whole where its beam covers the point, half where it
    /// goes past within the projector's reach, and not at all out of that.
    #[test]
    fn a_beam_that_covers_the_point_counts_twice_one_past_it_gpu() {
        use crate::blend_tests::{evaluate, shader_function};
        let common = crate::common_wgsl().replace("\r\n", "\n");
        // (at the origin, looking along +z, 90 degrees wide, a reach of 10)
        let source = "struct Light { pos_radius: vec4<f32>, color_falloff: vec4<f32> }
struct ProjectorLight { matrix: mat4x4<f32> }
var<private> listed: bool;
const WALK_HALF: u32 = 0x40000000u;
const WALK_REACHED: u32 = 0x1fffu;
const LIGHTS_PATH: bool = true;
fn lights_listed() -> bool { return listed; }
fn frame_light(i: i32) -> Light { return Light(vec4<f32>(0.0, 0.0, 0.0, 10.0), vec4<f32>(1.0, 1.0, 1.0, 0.5)); }
fn frame_projector(i: i32) -> ProjectorLight {
    return ProjectorLight(mat4x4<f32>(
        vec4<f32>(0.5, 0.0, 0.0, 0.0), vec4<f32>(0.0, 0.5, 0.0, 0.0), vec4<f32>(0.5, 0.5, 1.0, 1.0), vec4<f32>(0.0)));
}
// (two such projectors, on what a walk has in `at` beside the count)
fn rule(v: vec4<f32>) -> f32 {
    listed = v.w > 0.5;
    var at = 0x1abcc003u;
    at += beam_counts(at, beam_at(0, v.xyz));
    at += beam_counts(at, beam_at(0, v.xyz));
    if ((at & ~WALK_REACHED) != 0x1abcc000u) { return -1.0; }
    return f32((at & WALK_REACHED) - 3u);
}
"
        .to_owned()
            + &shader_function(&common, "ll_light_atten", &[])
            + &shader_function(&common, "beam_counts", &["BEAM_NONE", "BEAM_PAST", "BEAM_ON"])
            + &shader_function(&common, "beam_at", &[]);
        let cases = [
            ([0.0, 0.0, 5.0, 1.0], 2.0),
            ([4.0, -4.0, 5.0, 1.0], 2.0),
            ([6.0, 0.0, 5.0, 1.0], 1.0),
            ([0.0, -6.0, 5.0, 1.0], 1.0),
            ([0.0, 0.0, -5.0, 1.0], 0.0),
            ([0.0, 0.0, 11.0, 1.0], 0.0),
            // (no long list)
            ([0.0, 0.0, 5.0, 0.0], 0.0),
        ];
        let Some(results) = evaluate(&source, &cases.map(|(v, _)| v)) else {
            return;
        };
        for ((v, counts), result) in cases.iter().zip(results) {
            assert_eq!(result, *counts, "{v:?}");
        }
    }

    /// The walk of projectors ends, however many of them reach the point with
    /// their beams past it: 1,024 took ten times the frame's GPU time. A beam on
    /// the point is found behind up to 127 of those, and behind up to 63 others
    /// on the point.
    #[test]
    fn beams_past_a_point_end_the_walk_and_hide_none_behind_a_few_gpu() {
        use crate::blend_tests::{evaluate, shader_function};
        let common = crate::common_wgsl().replace("\r\n", "\n");
        let mut source = String::from(
            "struct Frame { light_grid: vec4<f32> }
struct Word { projectors: u32 }
struct List { words: array<Word, 128> }
var<private> frame: Frame;
var<private> light_list: List;
var<private> listed_point: vec3<f32>;
const LIGHTS_PATH: bool = true;
fn lights_listed() -> bool { return true; }
fn listed_word(k: u32, cell: vec3<u32>) -> u32 { return 0xffffffffu; }
fn within_at(k: u32) -> vec4<f32> { return vec4<f32>(0.0, 0.0, 0.0, 1.0); }
fn next_whole(walk: ptr<function, LightWalk>, most: u32) -> i32 { return -1; }
",
        );
        source += walk_struct(&common);
        let constants = ["WALK_FIRST", "WALK_HALF", "WALK_END_SHIFT", "WALK_PROJECTORS", "WALK_REACHED"];
        let walk = shader_function(&common, "next_listed", &constants);
        assert!(walk.contains("light_list.within[k]"));
        source += &walk.replace("light_list.within[k]", "within_at(k)");
        source += &shader_function(&common, "beam_counts", &["BEAM_NONE", "BEAM_PAST", "BEAM_ON"]);
        for name in ["next_light", "projector_walk"] {
            source += &shader_function(&common, name, &[]);
        }
        // v: the projectors, those at the start with their beams on the point,
        // the place of one more such; how many are walked, and 0.5 if that one
        // is among them
        source += &format!(
            "
fn rule(v: vec4<f32>) -> f32 {{
    frame.light_grid.w = {MOST_ON_A_FRAGMENT}.0;
    for (var k = 0u; k < 128u; k++) {{ light_list.words[k].projectors = 0xffffffffu; }}
    let blocks = u32(v.x) / 32u;
    var lights: LightWalk;
    lights.projectors = vec2<u32>(0xffffffffu, select(0u, 0xffffffffu, blocks > 1u));
    lights.spots = 2u | (blocks << WALK_END_SHIFT);
    var spots = projector_walk(lights);
    var walked = 0.0;
    var found = 0.0;
    for (var step = 0u; step <= 4096u; step++) {{
        let i = next_light(&spots);
        if (i < 0) {{ break; }}
        let on = f32(i) < v.y || f32(i) == v.z;
        spots.at += beam_counts(spots.at, select(BEAM_PAST, BEAM_ON, on));
        walked += 1.0;
        if (f32(i) == v.z) {{ found = 0.5; }}
    }}
    return walked + found;
}}"
        );
        let cases = [
            // none on the point: the walk ends all the same
            ([4096.0, 0.0, -1.0, 0.0], 128.0),
            ([1024.0, 0.0, -1.0, 0.0], 128.0),
            ([96.0, 0.0, -1.0, 0.0], 96.0),
            // one on it behind 64, 100 and 127 past it, and behind too many
            ([1024.0, 0.0, 64.0, 0.0], 127.5),
            ([1024.0, 0.0, 100.0, 0.0], 127.5),
            ([1024.0, 0.0, 127.0, 0.0], 128.5),
            ([1024.0, 0.0, 128.0, 0.0], 128.0),
            // all on it, as before; and some of each
            ([4096.0, 4096.0, -1.0, 0.0], 64.0),
            ([1024.0, 32.0, 90.0, 0.0], 95.5),
        ];
        let Some(results) = evaluate(&source, &cases.map(|(v, _)| v)) else {
            return;
        };
        for ((v, walked), result) in cases.iter().zip(results) {
            assert_eq!(result, *walked, "{v:?}");
        }
    }

    /// The production walk from its start (`light_walk` in common.wgsl): the
    /// first 64 lights from the uniform's sets, then the list's, each light
    /// whose three sets hold it once and in the list's order, the point
    /// lights and the projectors apart. Sets and ranges are made up.
    #[test]
    fn a_walk_goes_on_from_the_uniforms_lights_to_the_lists_gpu() {
        use crate::blend_tests::{evaluate, shader_function};
        let common = crate::common_wgsl().replace("\r\n", "\n");
        // (four columns, rows and slices: less than a kilobyte in a thread)
        let mut source = String::from(
            "struct Frame {
    params: vec4<f32>, light_grid: vec4<f32>, light_forward: vec4<f32>, light_mode: vec4<u32>, light_projectors: vec4<u32>,
    light_columns: array<vec4<u32>, 2>, light_rows: array<vec4<u32>, 2>, light_slices: array<vec4<u32>, 2>,
}
struct Word { columns: array<u32, 4>, rows: array<u32, 4>, slices: array<u32, 4>, projectors: u32 }
struct List { ranges: array<vec4<u32>, 4>, words: array<Word, 8> }
var<private> frame: Frame;
var<private> light_list: List;
var<private> seed: u32;
const LIGHTS_PATH: bool = true;
fn lights_listed() -> bool { return true; }
fn mixed(a: u32, b: u32) -> u32 {
    var h = seed * 0x9e3779b1u ^ (a * 0x85ebca77u) ^ (b * 0xc2b2ae3du);
    h ^= h >> 15u; h *= 0x2c1b3c6du; h ^= h >> 12u; h *= 0x297a2d39u; h ^= h >> 15u;
    return h;
}
fn tile_cell(world_pos: vec3<f32>, frag: vec2<f32>, grid: vec2<f32>, forward: vec3<f32>) -> vec3<u32> {
    return vec3<u32>(mixed(1u, 7u), mixed(2u, 7u), mixed(3u, 7u)) & vec3<u32>(3u);
}
// (whole blocks: none here, no end is asked; no block is out of reach)
fn next_whole(walk: ptr<function, LightWalk>, most: u32) -> i32 { return -1; }
",
        );
        source += walk_struct(&common);
        let constants = [
            "WALK_FIRST",
            "WALK_END_SHIFT",
            "WALK_PROJECTORS",
            "WALK_REACHED",
            "FOLD_BLEND_POINTS",
        ];
        source += &shader_function(&common, "listed_word", &constants);
        source += "var<private> listed_point: vec3<f32>;\n";
        for name in [
            "light_table_set",
            "cell_set",
            "light_set",
            "light_first",
            "listed_walk",
            "next_listed",
            "next_light",
            "light_walk",
            "projector_walk",
            "walk_any",
        ] {
            source += &shader_function(&common, name, &[]);
        }
        let within = "light_list.within[k]";
        assert!(source.contains(within));
        source = source.replace(within, "vec4<f32>(0.0, 0.0, 0.0, 1.0)");
        // v: the seed, the blocks, 1 for the projectors; how many lights the
        // walk gives, negative at the first one that is wrong
        source += "
fn rule(v: vec4<f32>) -> f32 {
    seed = u32(v.x);
    let words = u32(v.y);
    let spots = v.z == 1.0;
    frame.light_mode.x = 2u;
    // (a fixed number of turns: to write into these arrays, Direct3D's FXC, on
    // the merge queue's Windows machine, has to unroll the loop)
    for (var k = 0u; k < 8u; k++) {
        if (k >= words) { break; }
        light_list.words[k].projectors = mixed(k, 11u) & mixed(k, 12u);
        if (k < 2u) { frame.light_projectors[k] = light_list.words[k].projectors; }
        for (var c = 0u; c < 4u; c++) {
            let column = mixed(k * 32u + c, 20u) | mixed(k * 32u + c, 21u);
            let row = mixed(k * 32u + c, 22u) | mixed(k * 32u + c, 23u);
            // (a block in five has no light in the slice)
            let slice = select(mixed(k * 32u + c, 24u), 0u, mixed(k, 26u + c) % 5u == 0u);
            light_list.words[k].columns[c] = column;
            light_list.words[k].rows[c] = row;
            light_list.words[k].slices[c] = slice;
            let ranges = light_list.ranges[c];
            if (slice != 0u) {
                light_list.ranges[c] = vec4<u32>(select(ranges.x, k, ranges.y == 0u), k + 1u, ranges.zw);
            }
            if ((slice & light_list.words[k].projectors) != 0u) {
                light_list.ranges[c] = vec4<u32>(light_list.ranges[c].xy, select(ranges.z, k, ranges.w == 0u), k + 1u);
            }
            if (k < 2u) {
                let at = (c & 1u) * 2u + k;
                frame.light_columns[c >> 1u][at] = column;
                frame.light_rows[c >> 1u][at] = row;
                frame.light_slices[c >> 1u][at] = slice;
            }
        }
    }
    let cell = tile_cell(vec3<f32>(0.0), vec2<f32>(0.0), vec2<f32>(0.0), vec3<f32>(0.0));
    var walk = light_walk(vec3<f32>(0.0), vec2<f32>(0.0));
    let any_light = walk_any(walk);
    if (spots) { walk = projector_walk(walk); }
    var given = 0u;
    for (var i = 0u; i < words * 32u; i++) {
        let word = light_list.words[i >> 5u];
        let held = word.columns[cell.x] & word.rows[cell.y] & word.slices[cell.z] & select(~word.projectors, word.projectors, spots);
        if (((held >> (i & 31u)) & 1u) == 0u) { continue; }
        if (next_light(&walk) != i32(i) || !any_light) { return -1.0 - f32(i); }
        walk.at += 1u;
        given++;
    }
    return select(-1000.0, f32(given), next_light(&walk) == -1);
}";
        let cases: Vec<[f32; 4]> = (1..60)
            .flat_map(|seed| [3.0, 5.0, 8.0].map(|words| [seed as f32, words]))
            .flat_map(|[seed, words]| [0.0, 1.0].map(|spots| [seed, words, spots, 0.0]))
            .collect();
        let Some(results) = evaluate(&source, &cases) else {
            return;
        };
        for (v, given) in cases.iter().zip(&results) {
            assert!(*given >= 0.0, "{v:?}: {given}");
        }
        assert!(
            results.iter().sum::<f32>() > 20.0 * results.len() as f32 / 2.0,
            "walks of many lights"
        );
    }

    /// One light stands for the point lights of a block that stand together:
    /// their colours in all, amid them, from further away than they are
    /// apart. None does for lamps far apart, and the projectors are not in it.
    #[test]
    fn one_light_stands_for_a_block_of_lamps() {
        let lamp = |x: f32, red: f32, radius: f32| PointLight {
            color: Vec3::new(red, 0.5, 0.0),
            ..light(Vec3::new(x, 20.0, 30.0), radius, false)
        };
        let spot = light(Vec3::new(50.0, 0.0, 0.0), 10.0, true);
        let (near, from) = whole(&[lamp(10.0, 0.5, 6.0), spot, lamp(12.0, 2.5, 6.0)], BLOCK_SPREAD);
        // (each dimmed by its falloff of 0.5, to 1 / 1.5 squared)
        let dimmed = Vec3::new(3.0, 1.0, 0.0) / 2.25;
        assert!(Vec3::from_slice(&near.color_falloff).abs_diff_eq(dimmed, 1e-6) && near.color_falloff[3] == 0.0);
        // (the second lamp counts three times as much: 1 against 3)
        let place = glam::Vec4::new(11.5, 20.0, 30.0, 6.0);
        assert!(glam::Vec4::from(near.pos_radius).abs_diff_eq(place, 1e-4));
        assert!((from - 1.5 * WHOLE_FROM).abs() < 1e-4);
        for apart in [
            [lamp(10.0, 1.0, 6.0), lamp(15.0, 1.0, 6.0)],
            [lamp(10.0, 1.0, 6.0), lamp(10.0, 1.0, 12.0)],
        ] {
            assert_eq!(whole(&apart, BLOCK_SPREAD).1, NOWHERE);
        }
        // black lamps and none at all: a place all the same, and no light
        let black = PointLight {
            color: Vec3::ZERO,
            ..lamp(10.0, 0.0, 6.0)
        };
        for none in [&[black][..], &[spot], &[]] {
            let (light, _) = whole(none, BLOCK_SPREAD);
            assert!(light.pos_radius.iter().all(|v| v.is_finite()) && light.color_falloff[..3] == [0.0; 3]);
        }
    }

    /// Lamps of any falloff at one place are one light as bright as they are,
    /// at any distance: by their mean falloff it was a fifth too dim.
    #[test]
    fn lamps_of_several_falloffs_are_one_light_as_bright_gpu() {
        use crate::blend_tests::{evaluate, shader_function};
        let lamps: Vec<PointLight> = (0..32)
            .map(|i| PointLight {
                falloff: [0.125, 1.0, 0.0][i % 3],
                ..light(Vec3::new(3.0, 4.0, 5.0), 8.0, false)
            })
            .collect();
        let one = whole(&lamps, BLOCK_SPREAD).0.color_falloff;
        let atten = shader_function(&crate::common_wgsl().replace("\r\n", "\n"), "ll_light_atten", &[]);
        let source = atten + "fn rule(v: vec4<f32>) -> f32 { return v.z * ll_light_atten(v.x, v.y); }";
        for d in [0.0, 0.3, 0.9] {
            let each = lamps.iter().map(|l| [d, l.falloff, l.color.x, 0.0]);
            let cases: Vec<[f32; 4]> = each.chain([[d, one[3], one[0], 0.0]]).collect();
            let Some(mut lit) = evaluate(&source, &cases) else {
                return;
            };
            let (one, all) = (lit.pop().expect("the one light"), lit.iter().sum::<f32>());
            assert!(all > 0.0 && (one / all - 1.0).abs() < 1e-3, "{d}: {one} for {all}");
        }
    }

    /// A softbox past the uniform's lights asks for its shader path too: without
    /// it its shadow had the edge of a lamp with no size.
    #[test]
    fn a_softbox_anywhere_in_the_list_is_seen() {
        let sized = |size: f32| {
            let mut l = light(Vec3::ZERO, 10.0, true);
            l.projector.as_mut().expect("a projector").light_radius = size;
            l
        };
        let mut lights = vec![light(Vec3::ZERO, 10.0, false); 100];
        lights[90] = sized(0.5);
        lights[91] = sized(0.0);
        assert!(softbox_among(&lights, &[-1, 91, 90, -1]));
        // (no size, no map, no projector, no light, the shelter's map)
        assert!(!softbox_among(&lights, &[91, -1, 3, 4000, -2]));
    }

    /// A studio light below zero beside 1,024 lamps: a fragment still takes 64 of
    /// them one by one and the studio's lights still shine no brighter than 1,
    /// while the G-buffer says what that light leaves of a surface (`gbuf_steps`).
    /// Both stood in `light_projectors.zw` for a while: the end of the walk was then
    /// the steps of that channel, or none without such a light.
    #[test]
    fn a_light_below_zero_and_a_long_list_share_no_word_gpu() {
        use crate::blend_tests::{evaluate, shader_function};
        use crate::renderer::gbuf_steps;
        let mut lamps = vec![light(Vec3::ZERO, 10.0, false); 1024];
        for (i, studio) in lamps.iter_mut().take(3).enumerate() {
            studio.source_id = (1 << 24) + i as u32;
        }
        lamps[2].color = -lamps[2].color;
        let mut sets = LightSets::whole();
        assert_eq!(read_by(&mut sets, &lamps), 1024);
        let common = crate::common_wgsl().replace("\r\n", "\n");
        let object = crate::object_wgsl().replace("\r\n", "\n");
        let mut source = String::from(
            "struct Frame { light_grid: vec4<f32>, light_forward: vec4<f32>, light_projectors: vec4<u32> }
struct Word { projectors: u32 }
struct List { words: array<Word, 32> }
var<private> frame: Frame;
var<private> light_list: List;
var<private> listed_point: vec3<f32>;
const LIGHTS_PATH: bool = true;
fn lights_listed() -> bool { return true; }
fn listed_word(k: u32, cell: vec3<u32>) -> u32 { return 0xffffffffu; }
fn within_at(k: u32) -> vec4<f32> { return vec4<f32>(0.0, 0.0, 0.0, 1.0); }
fn next_whole(walk: ptr<function, LightWalk>, most: u32) -> i32 { return -1; }
",
        );
        source += walk_struct(&common);
        let constants = ["WALK_FIRST", "WALK_END_SHIFT", "WALK_PROJECTORS", "WALK_REACHED"];
        let walk = shader_function(&common, "next_listed", &constants);
        assert!(walk.contains("light_list.within[k]"));
        source += &walk.replace("light_list.within[k]", "within_at(k)");
        for name in ["next_light", "metal_and_left", "metal_left_of"] {
            source += &shader_function(&common, name, &[]);
        }
        source += &shader_function(&object, "highlight_most", &[]);
        // v: what is asked, then of what: how many lamps come one by one, how
        // bright light `y` of `z` times the most may shine, and the metallic `y`
        // and what is left `z` as the G-buffer gives them back
        source += "
fn rule(v: vec4<f32>) -> f32 {
    frame.light_grid = GRID;
    frame.light_forward = FORWARD;
    frame.light_projectors = vec4<u32>(0u, 0u, STEPS);
    if (v.x == 1.0) { return highlight_most(i32(v.y), vec3<f32>(v.z * 3.25)); }
    let back = metal_left_of(metal_and_left(v.y, v.z));
    if (v.x == 2.0) { return back.x; }
    if (v.x == 3.0) { return back.y; }
    var walk: LightWalk;
    walk.held = vec2<u32>(0xffffffffu, 0u);
    walk.words = 2u | (32u << WALK_END_SHIFT);
    var given = 0.0;
    for (var step = 0u; step < 1100u; step++) {
        if (next_light(&walk) < 0) { break; }
        walk.at += 1u;
        given += 1.0;
    }
    return given;
}
";
        let vec4 = |v: [f32; 4]| format!("vec4<f32>({:?}, {:?}, {:?}, {:?})", v[0], v[1], v[2], v[3]);
        let formats = [wgpu::TextureFormat::Rgba16Unorm, wgpu::TextureFormat::Rgba8Unorm];
        for (format, dark) in formats.into_iter().flat_map(|format| [(format, true), (format, false)]) {
            let list = &lamps[..if dark { 1024 } else { 2 }];
            // (as the renderer asks: of the uniform's lights, the studio's among them)
            let takes = list.iter().take(crate::light_tiles::LIGHTS).any(PointLight::takes_light);
            assert_eq!(takes, dark);
            let [metal, left] = gbuf_steps(format, true, takes);
            let source = source
                .replace("GRID", &vec4(sets.grid))
                .replace("FORWARD", &vec4(sets.forward))
                .replace("STEPS", &format!("vec2<u32>({metal}u, {left}u)"));
            let cases = [
                ([0.0; 4], 64.0),
                ([1.0, 0.0, 4.0, 0.0], 1.0),
                ([1.0, 2.0, 4.0, 0.0], 1.0),
                ([1.0, 3.0, 4.0, 0.0], 4.0),
                ([2.0, 1.0, 0.5, 0.0], 1.0),
                ([3.0, 0.0, 0.5, 0.0], if dark { 0.5 } else { 1.0 }),
                ([3.0, 0.0, 1.0, 0.0], 1.0),
            ];
            let Some(results) = evaluate(&source, &cases.map(|(v, _)| v)) else {
                return;
            };
            for ((v, expected), result) in cases.iter().zip(results) {
                assert!((result - expected).abs() < 1e-4, "{format:?}, dark {dark}, {v:?}: {result}");
            }
        }
    }

    /// `light_projectors.zw` is the G-buffer's alone, in the shaders and where the
    /// renderer writes it, and the list's numbers are read with the list only.
    #[test]
    fn no_word_of_the_list_is_one_of_the_gbuffers() {
        let read = |source: &str| source.replace("\r\n", "\n");
        let common = read(crate::common_wgsl());
        let mut shaders = common.clone();
        for channel in ["metal_and_left", "metal_left_of"] {
            let function = crate::blend_tests::shader_function(&common, channel, &[]);
            assert!(function.contains("frame.light_projectors.zw"), "{channel}");
            shaders = shaders.replace(function.trim_end(), "");
        }
        shaders += &read(crate::object_wgsl());
        shaders += &read(include_str!("shaders/env.wgsl"));
        shaders += &read(include_str!("shaders/fog.wgsl"));
        for line in shaders.lines().map(|line| line.split("//").next().unwrap_or_default()) {
            let words = line.split("frame.light_projectors").skip(1);
            assert!(words.into_iter().all(|rest| rest.starts_with(".xy")), "{line}");
        }
        let renderer = read(include_str!("renderer.rs"));
        let written: Vec<&str> = renderer
            .lines()
            .filter(|line| {
                line.split_once("light_projectors[")
                    .is_some_and(|(_, rest)| rest.contains("= ") || rest.contains("copy_from_slice"))
            })
            .collect();
        assert!(
            written.len() == 2 && written[0].contains("[i / 32] |=") && written[1].contains("[2..].copy_from_slice(&gbuf_steps("),
            "{written:?}"
        );
    }

    /// A studio light below zero (`PointLight::takes_light`) takes as much from
    /// a surface with a long list as without: a light that stands for a block
    /// adds to what the others give and to nothing it takes.
    #[test]
    fn a_light_below_zero_takes_as_much_beside_a_long_list_gpu() {
        use crate::blend_tests::{evaluate, shader_function};
        let common = crate::common_wgsl().replace("\r\n", "\n");
        let mut source = crate::light_skip_tests::surroundings(&common);
        for (was, now) in [
            (
                "const LIGHTS_PATH: bool = false;",
                "const LIGHTS_PATH: bool = true;\nvar<private> blocks: u32;",
            ),
            (
                "fn lights_listed() -> bool { return false; }",
                "fn lights_listed() -> bool { return true; }",
            ),
            (
                "fn next_listed(walk: ptr<function, LightWalk>) -> i32 { return -1; }",
                "fn next_listed(walk: ptr<function, LightWalk>) -> i32 {
    if (((*walk).at & WALK_PROJECTORS) != 0u || (*walk).words >= blocks) { return -1; }
    (*walk).words += 1u;
    return 4096;
}",
            ),
            (
                "fn frame_light(i: i32) -> Light { return frame.lights[i]; }",
                "fn frame_light(i: i32) -> Light { return frame.lights[select(i, 2, i >= 4096)]; }",
            ),
            ("    var lt = frame.lights[i];\n", "    var lt = frame_light(i);\n"),
        ] {
            assert_eq!(source.matches(was).count(), 1, "{was}");
            source = source.replace(was, now);
        }
        for name in [
            "shade_pbr",
            "ll_local_diffuse",
            "ll_pbr_light",
            "ll_pbr_diffuse_color",
            "ll_classic_pbr_local",
        ] {
            source += &shader_function(&common, name, &[]);
        }
        source += "
var<private> local: vec3<f32>;
fn taken(which: f32, dark: f32, there: u32) -> vec3<f32> {
    blocks = there;
    lamps = vec2<u32>(3u, 0u);
    frame.sun_dir = vec4<f32>(0.0, 0.0, 1.0, 1.0);
    let at = vec4<f32>(0.5, 0.2, 3.0, 10.0);
    frame.lights[0] = Light(at, vec4<f32>(vec3<f32>(dark), 0.5));
    frame.lights[1] = Light(at, vec4<f32>(3.0, 2.0, 1.0, 0.5));
    frame.lights[2] = Light(at, vec4<f32>(6.0, 4.0, 2.0, 0.5));
    let n = vec3<f32>(0.0, 0.0, 1.0);
    let base = vec3<f32>(0.5);
    let frag = vec2<f32>(0.0);
    if (which < 0.5) {
        local = ll_local_diffuse(base, n, vec3<f32>(0.0), frag);
    } else if (which < 1.5) {
        local = ll_classic_pbr_local(base, 0.0, 0.6, n, n, vec3<f32>(0.0), frag);
    } else {
        _ = shade_pbr(base, 0.0, 0.6, 0.6, 1.0, n, n, vec3<f32>(0.0), 1.0, frag, false);
        local = shade_pbr_local;
    }
    return lamps_taken;
}
// v: which surface, the dark light's strength, the blocks after it
fn rule(v: vec4<f32>) -> f32 {
    let alone = taken(v.x, v.y, 0u);
    let lamp = local;
    let among = taken(v.x, v.y, u32(v.z));
    var out = 0u;
    if (all(alone > vec3<f32>(0.0)) && same(alone, among)) { out |= 1u; }
    if (same(local, lamp * (1.0 + 2.0 * v.z))) { out |= 2u; }
    return f32(out);
}";
        let cases: Vec<[f32; 4]> = (0..3)
            .flat_map(|which| [[-0.3, 1.0], [-3.25, 9.0]].map(|[dark, blocks]| [which as f32, dark, blocks, 0.0]))
            .collect();
        let Some(results) = evaluate(&source, &cases) else {
            return;
        };
        for (v, result) in cases.iter().zip(results) {
            assert_eq!(result, 3.0, "{v:?}");
        }
    }

    /// Every lighting loop counts the lights that reach its fragment: one
    /// that did not would have no end in a stack.
    #[test]
    fn every_loop_counts_the_lights_that_reach_its_fragment() {
        for source in [crate::common_wgsl(), crate::env_wgsl(), crate::object_wgsl()] {
            let loops: Vec<&str> = source.split("i = next_light(&").skip(1).collect();
            assert!(!loops.is_empty() && loops.len().is_multiple_of(2), "each loop's start and its step");
            for step in loops.chunks(2).map(|l| l[1]) {
                let (walk, body) = step.split_once(')').expect("the walk's name");
                let body = &body[..body.find("\n    }").expect("the loop's end")];
                assert!(body.contains(&format!("{walk}.at += ")), "{walk}: {body}");
            }
        }
    }

    #[test]
    fn a_projector_is_found_at_its_place_in_the_list() {
        let camera = camera(Vec3::ZERO);
        let list = lights(500, camera.eye, 9);
        let sets = sets_of(&camera, &list);
        let mut at = 0;
        for (i, l) in list.iter().enumerate() {
            assert_eq!(sets.projector_of(i), l.projector.is_some().then_some(at), "light {i}");
            at += usize::from(l.projector.is_some());
        }
        assert_eq!(at, 100);
    }

    /// What keeps a long list affordable: a fragment reads a few of its 128
    /// blocks, and none for a slice without lights.
    #[test]
    fn a_fragment_reads_few_of_the_blocks() {
        let camera = camera(Vec3::new(120.0, 90.0, 25.0));
        // face lights 2 m apart on the ground around
        let mut list: Vec<PointLight> = (0..MAX as i32)
            .map(|i| {
                let at = Vec3::new((i % 64 - 32) as f32 * 2.0, (i / 64 - 32) as f32 * 2.0, -1.0);
                light(camera.eye + at, 4.5, false)
            })
            .collect();
        list.sort_by(|a, b| a.position.distance(camera.eye).total_cmp(&b.position.distance(camera.eye)));
        let sets = sets_of(&camera, &list);
        let read: usize = points(&camera, 5).map(|(x, y, depth, _)| walk(&sets, x, y, depth, false).1).sum();
        assert!(read < 400 * 48, "{} blocks a fragment", read as f32 / 400.0);
        assert_eq!(walk(&sets, 640.0, 360.0, 0.1, true).1, 0, "no projector, no block read for them");
        let none = sets_of(&camera, &[]);
        assert!(none.ranges.iter().all(|r| *r == [0; 4]));
    }

    /// The time the render thread spends on a full list (`--ignored`, in a
    /// release build).
    #[test]
    #[ignore = "a measurement"]
    fn the_time_a_full_list_takes() {
        let camera = camera(Vec3::new(120.0, 90.0, 25.0));
        let mut sets: Box<Sets> = bytemuck::zeroed_box();
        for n in [64, 256, 1024, 2048, 4096] {
            let list = lights(n, camera.eye, 11);
            let start = std::time::Instant::now();
            for _ in 0..200 {
                std::hint::black_box(fill(&mut sets, &camera, std::hint::black_box(&list), true));
            }
            println!("{n} lights: {:.1} us", start.elapsed().as_secs_f64() * 1e6 / 200.0);
        }
    }
}
