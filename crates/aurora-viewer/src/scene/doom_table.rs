//! DOOM's level as a model on a table (`crate::doom`): the floors and the
//! walls of the running game, its monsters as the flat pictures they are,
//! drawn in the world for this viewer only. Nothing of it reaches the grid,
//! and it is no object of the world.
//!
//! The level and the pictures are read from the game file on background
//! threads (`aurora_doom::{wad, level, art, model}`); what moves comes from
//! the game with each of its tics. Each sector is a mesh, made again when a
//! door or a lift moves it; each picture is loaded the first time something
//! shows it.

use super::jobs::caught;
use aurora_doom::art::Art;
use aurora_doom::level::Level;
use aurora_doom::model::{self, Cover, Group, Part};
use aurora_doom::moving::{Moving, Thing};
use aurora_doom::wad::Wad;
use aurora_render::types::flags;
use aurora_render::{DrawCmd, DrawLists, DrawRecord, MeshAlloc, MipLevel, Renderer, ShadowCaster, Vertex, build_mips};
use crossbeam_channel::{Receiver, Sender, TryRecvError};
use glam::{Mat4, Quat, Vec2, Vec3, Vec4};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Each texel of the game is drawn as so many, so that the filter of the
/// world's textures keeps it square.
const TEXELS: usize = 2;
/// Empty texels around a thing's picture: the filter must not bring one edge
/// next to the other.
const MARGIN: usize = 2;
/// The slab under the level: how far it goes past it, and its thickness
/// (units of the level).
const SLAB_PAST: f32 = 48.0;
const SLAB: f32 = 40.0;
/// The colour of the slab and of the cut sides of the model.
const PLAIN: [f32; 3] = [0.028, 0.026, 0.03];
/// How much of the light of the place the model takes, and the light it
/// gives off where the game is fully lit: it is seen in a dark place as in
/// daylight.
const TAKEN: f32 = 0.55;
const GIVEN: f32 = 1.6;
/// How far the things lean back towards who looks at them from above, as a
/// share of the angle they are seen from.
const LEAN: f32 = 0.45;
/// Pictures given to the GPU per frame at most.
const UPLOADS: usize = 24;
/// Time before what the GPU refused is given to it again: its memory was full.
const RETRY: Duration = Duration::from_secs(5);
/// A thing that moved further than this in a tic was teleported (units).
const JUMP: f32 = 128.0;

/// Where the table is and what its game shows this frame.
pub struct Stage<'a> {
    pub file: &'a Path,
    /// The level's own name ("E1M1").
    pub level: &'a str,
    pub now: &'a Arc<Moving>,
    pub before: &'a Arc<Moving>,
    /// How far between the two, 0 to 1.
    pub between: f32,
    pub place: Place,
    pub eye: Vec3,
}

/// Where the model stands in the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// The middle of the table, on the ground.
    pub center: Vec3,
    /// The way the level's east goes (radians around the vertical).
    pub turn: f32,
    /// The longest side of the level (m).
    pub size: f32,
}

/// The level's measures, which place it on its table.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extent {
    middle: Vec2,
    /// Half its sides, slab included.
    half: Vec2,
    under: f32,
}

impl Extent {
    fn of(level: &Level, moving: &Moving) -> Self {
        let [low, high] = level.corners.map(Vec2::from_array);
        Self {
            middle: (low + high) * 0.5,
            half: (high - low) * 0.5 + SLAB_PAST,
            under: model::underside(moving),
        }
    }

    /// Metres per unit of the level.
    pub fn scale(&self, place: &Place) -> f32 {
        place.size / (self.half.max_element() * 2.0).max(1.0)
    }

    /// From the level's units to the world.
    pub fn to_world(self, place: &Place) -> Mat4 {
        Mat4::from_scale_rotation_translation(Vec3::splat(self.scale(place)), Quat::from_rotation_z(place.turn), place.center)
            * Mat4::from_translation(-self.middle.extend(self.under - SLAB))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Image {
    Flat(u16),
    Texture(u16),
    Sprite(usize),
}

/// A picture ready for the GPU, with the size of its drawing in units, its
/// margin included, and where a thing stands in it.
struct Drawn {
    mips: Vec<(u32, u32, Vec<u8>)>,
    size: Vec2,
    foot: Vec2,
}

enum Picture {
    Loading,
    Ready {
        slot: u32,
        size: Vec2,
        foot: Vec2,
    },
    /// It cannot be read.
    Broken,
    /// The GPU had no room for it then.
    Refused(Instant),
}

struct Source {
    wad: Wad,
    art: Art,
}

fn read_source(path: &Path) -> Result<Source, String> {
    let wad = Wad::read(std::fs::read(path).map_err(|e| e.to_string())?).ok_or("not a game file")?;
    let art = Art::read(&wad).ok_or("its pictures cannot be read")?;
    Ok(Source { wad, art })
}

fn draw(source: &Source, image: Image) -> Option<Drawn> {
    let (picture, foot, margin) = match image {
        Image::Flat(number) => (source.art.flat(&source.wad, number)?, Vec2::ZERO, 0),
        Image::Texture(number) => (source.art.texture(&source.wad, number)?, Vec2::ZERO, 0),
        Image::Sprite(lump) => {
            let sprite = source.art.sprite(&source.wad, lump)?;
            (sprite.picture, Vec2::new(sprite.left, sprite.top), MARGIN)
        }
    };
    let room = (picture.width * TEXELS + margin, picture.height * TEXELS + margin);
    let large = picture.enlarged(TEXELS, room);
    let (width, height) = (large.width as u32, large.height as u32);
    Some(Drawn {
        mips: build_mips(width, height, large.rgba, 12),
        size: Vec2::new(width as f32, height as f32) / TEXELS as f32,
        foot,
    })
}

/// The vertices of a part around the level's middle.
fn vertices(part: &Part, middle: Vec2) -> Vec<Vertex> {
    part.corners
        .iter()
        .map(|c| {
            let position = [c.position[0] - middle.x, c.position[1] - middle.y, c.position[2]];
            // (the shaders read a texture from its bottom)
            Vertex::new(position, c.normal, [c.uv[0], 1.0 - c.uv[1]])
        })
        .collect()
}

struct Built {
    name: String,
    level: Level,
    extent: Extent,
    /// The moment its parts show.
    shown: Arc<Moving>,
    parts: Vec<(Part, Vec<Vertex>)>,
}

fn build(source: &Source, name: &str, moving: &Arc<Moving>) -> Option<Built> {
    let level = Level::read(&source.wad, name).filter(|l| l.around.len() == moving.sectors.len() && l.sides.len() == moving.sides.len())?;
    let extent = Extent::of(&level, moving);
    let parts = (0..level.around.len())
        .map(|sector| {
            let part = model::part(&level, moving, sector, extent.under, |n| source.art.texture_size(n));
            let vertices = vertices(&part, extent.middle);
            (part, vertices)
        })
        .collect();
    Some(Built {
        name: name.to_owned(),
        level,
        extent,
        shown: moving.clone(),
        parts,
    })
}

/// A face of the model: what its record says, to write it again only when
/// that changes.
struct Face {
    group: Group,
    record: Option<u32>,
    said: Option<(u32, u8, u32)>,
}

#[derive(Default)]
struct Sector {
    mesh: Option<MeshAlloc>,
    corners: usize,
    faces: Vec<Face>,
    center: Vec3,
    radius: f32,
}

impl Sector {
    fn free(&mut self, renderer: &mut Renderer) {
        if let Some(mesh) = self.mesh.take() {
            renderer.free_mesh(mesh);
        }
        for record in self.faces.drain(..).filter_map(|f| f.record) {
            renderer.records.free(record);
        }
    }

    /// Shows `part`, in its place when the shape has the same corners.
    fn show(&mut self, renderer: &mut Renderer, part: &Part, vertices: &[Vertex]) {
        let same = self.corners == vertices.len() && self.faces.iter().map(|f| &f.group).eq(&part.groups);
        if !(same && self.mesh.is_some_and(|mesh| renderer.update_mesh_vertices(mesh, vertices))) {
            self.free(renderer);
            if !part.indices.is_empty() {
                self.mesh = renderer.upload_mesh(vertices, &part.indices);
            }
            self.corners = vertices.len();
            self.faces = part
                .groups
                .iter()
                .map(|group| Face {
                    group: group.clone(),
                    record: None,
                    said: None,
                })
                .collect();
        }
        let (mut low, mut high) = (Vec3::MAX, Vec3::MIN);
        for v in vertices {
            low = low.min(Vec3::from_array(v.pos));
            high = high.max(Vec3::from_array(v.pos));
        }
        if vertices.is_empty() {
            (low, high) = (Vec3::ZERO, Vec3::ZERO);
        }
        self.center = (low + high) * 0.5;
        self.radius = (high - low).length() * 0.5;
    }
}

struct Model {
    name: String,
    level: Level,
    extent: Extent,
    shown: Arc<Moving>,
    sectors: Vec<Sector>,
    slab: Option<MeshAlloc>,
    slab_record: Option<u32>,
    /// Where its records say it stands.
    at: Mat4,
    /// Counts the places it stood at.
    places: u32,
    /// When what is missing was last looked for.
    checked: Instant,
}

impl Model {
    fn new(renderer: &mut Renderer, built: Built) -> Self {
        let sectors = built
            .parts
            .iter()
            .map(|(part, vertices)| {
                let mut sector = Sector::default();
                sector.show(renderer, part, vertices);
                sector
            })
            .collect();
        let (corners, indices) = slab(&built.extent);
        Self {
            name: built.name,
            level: built.level,
            extent: built.extent,
            shown: built.shown,
            sectors,
            slab: renderer.upload_mesh(&corners, &indices),
            slab_record: None,
            at: Mat4::ZERO,
            places: 0,
            checked: Instant::now(),
        }
    }

    /// Makes a sector again, as it is `now`.
    fn remake(&mut self, renderer: &mut Renderer, source: &Source, now: &Moving, sector: usize) {
        let part = model::part(&self.level, now, sector, self.extent.under, |n| source.art.texture_size(n));
        self.sectors[sector].show(renderer, &part, &vertices(&part, self.extent.middle));
    }

    /// Gives the GPU again, from time to time, what it had no room for.
    fn complete(&mut self, renderer: &mut Renderer, source: &Source) {
        if self.checked.elapsed() < RETRY {
            return;
        }
        self.checked = Instant::now();
        if self.slab.is_none() {
            let (corners, indices) = slab(&self.extent);
            self.slab = renderer.upload_mesh(&corners, &indices);
        }
        let now = self.shown.clone();
        for sector in 0..self.sectors.len() {
            if self.sectors[sector].mesh.is_none() && self.sectors[sector].corners > 0 {
                self.remake(renderer, source, &now, sector);
            }
        }
    }

    fn free(&mut self, renderer: &mut Renderer) {
        for sector in &mut self.sectors {
            sector.free(renderer);
        }
        if let Some(mesh) = self.slab.take() {
            renderer.free_mesh(mesh);
        }
        if let Some(record) = self.slab_record.take() {
            renderer.records.free(record);
        }
    }
}

/// The slab the level stands on: a box without its underside.
fn slab(extent: &Extent) -> (Vec<Vertex>, Vec<u16>) {
    let (x, y) = (extent.half.x, extent.half.y);
    let (low, high) = (extent.under - SLAB, extent.under);
    let mut corners = Vec::new();
    let mut indices = Vec::new();
    let mut face = |normal: [f32; 3], at: [[f32; 3]; 4]| {
        let first = corners.len() as u16;
        corners.extend(at.map(|p| Vertex::new(p, normal, [0.0, 0.0])));
        indices.extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
    };
    face([0.0, 0.0, 1.0], [[-x, -y, high], [x, -y, high], [x, y, high], [-x, y, high]]);
    face([0.0, -1.0, 0.0], [[-x, -y, low], [x, -y, low], [x, -y, high], [-x, -y, high]]);
    face([1.0, 0.0, 0.0], [[x, -y, low], [x, y, low], [x, y, high], [x, -y, high]]);
    face([0.0, 1.0, 0.0], [[x, y, low], [-x, y, low], [-x, y, high], [x, y, high]]);
    face([-1.0, 0.0, 0.0], [[-x, y, low], [-x, -y, low], [-x, -y, high], [-x, y, high]]);
    (corners, indices)
}

/// The light of a sector, 0 to 1, as the eye reads the game's: its darkest
/// places are nearly black there.
fn brightness(light: u8, flash: u8) -> f32 {
    let light = (f32::from(light) + 16.0 * f32::from(flash)).min(255.0) / 255.0;
    0.06 + 0.94 * light.powf(1.25)
}

fn record(model: Mat4, slot: u32, light: f32) -> DrawRecord {
    let white = aurora_render::textures::WHITE;
    let (taken, given) = (TAKEN * (0.35 + 0.65 * light), GIVEN * light);
    DrawRecord {
        model: model.to_cols_array_2d(),
        base_color: [taken, taken, taken, 1.0],
        emissive: [given, given, given, 0.0],
        params: [0.0, 0.0, 1.0, 0.5],
        tex: [slot, aurora_render::textures::FLAT_NORMAL, white, slot],
        spec_color: [1.0, 1.0, 0.0, 0.0],
        flags: [flags::PBR, 0, 0, 0],
        ..Default::default()
    }
}

fn plain_record(model: Mat4) -> DrawRecord {
    let white = aurora_render::textures::WHITE;
    DrawRecord {
        base_color: [PLAIN[0], PLAIN[1], PLAIN[2], 1.0],
        emissive: [PLAIN[0] * 0.3, PLAIN[1] * 0.3, PLAIN[2] * 0.3, 0.0],
        ..record(model, white, 1.0)
    }
}

/// The side of a thing that shows, 0 to 7 from its front (R_ProjectSprite).
fn side(angle: f32, to_eye: Vec2) -> u8 {
    let seen = to_eye.y.atan2(to_eye.x) - angle + std::f32::consts::PI / 8.0;
    ((seen / std::f32::consts::FRAC_PI_4).floor() as i32).rem_euclid(8) as u8
}

/// Where a thing is between two tics.
fn between(thing: &Thing, before: Option<&Thing>, t: f32) -> Vec3 {
    let to = Vec3::from_array(thing.position);
    match before.map(|b| Vec3::from_array(b.position)) {
        Some(from) if from.distance(to) < JUMP => from.lerp(to, t),
        _ => to,
    }
}

/// The quad of a thing's picture, standing at `at` (the level's units):
/// turned to the eye and leaning back from it. Its corners are -½ to ½
/// across and 0 to 1 up.
fn standing(at: Vec3, eye: Vec3, size: Vec2, foot: Vec2, mirrored: bool) -> Mat4 {
    let to_eye = eye - at;
    let flat = to_eye.truncate().normalize_or(Vec2::NEG_Y);
    let right = Vec3::new(-flat.y, flat.x, 0.0);
    let lean = to_eye.z.atan2(to_eye.truncate().length()).clamp(0.0, 1.5) * LEAN;
    let up = Vec3::Z * lean.cos() - flat.extend(0.0) * lean.sin();
    // the empty margin is on the right of the picture and under it
    // (on its left once mirrored, where the game keeps the same offset)
    let margin = MARGIN as f32 / TEXELS as f32;
    let start = if mirrored { foot.x + margin } else { foot.x };
    let middle = at + right * (size.x * 0.5 - start) + up * (foot.y - size.y);
    Mat4::from_cols(
        (right * size.x).extend(0.0),
        (up * size.y).extend(0.0),
        right.cross(up).extend(0.0),
        middle.extend(1.0),
    )
}

enum Reading<T> {
    Wanted,
    Busy(Receiver<T>),
    Failed,
}

impl<T: Send + 'static> Reading<T> {
    fn start(work: impl FnOnce() -> T + Send + 'static) -> Self {
        let (send, receive) = crossbeam_channel::bounded(1);
        rayon::spawn(move || {
            // (a panic would end the viewer: it is a failure of this file)
            if let Some(done) = caught(work) {
                let _ = send.send(done);
            }
        });
        Self::Busy(receive)
    }

    fn take(&mut self) -> Option<T> {
        let Self::Busy(receive) = self else { return None };
        match receive.try_recv() {
            Ok(done) => {
                *self = Self::Wanted;
                Some(done)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                *self = Self::Failed;
                None
            }
        }
    }
}

pub struct DoomTable {
    file: PathBuf,
    source: Option<Arc<Source>>,
    reading: Reading<Result<Source, String>>,
    building: Reading<(String, Option<Built>)>,
    /// A level that could not be made into a model is not tried again.
    refused: Option<String>,
    model: Option<Model>,
    pictures: HashMap<Image, Picture>,
    arrived: (Sender<(Image, Option<Drawn>)>, Receiver<(Image, Option<Drawn>)>),
    /// The quad of the things, and a record for each one drawn.
    quad: Option<MeshAlloc>,
    records: Vec<u32>,
    solid: Vec<(DrawCmd, Vec3, f32)>,
    cut_out: Vec<(DrawCmd, Vec3, f32)>,
}

impl Default for DoomTable {
    fn default() -> Self {
        Self {
            file: PathBuf::new(),
            source: None,
            reading: Reading::Wanted,
            building: Reading::Wanted,
            refused: None,
            model: None,
            pictures: HashMap::new(),
            arrived: crossbeam_channel::unbounded(),
            quad: None,
            records: Vec::new(),
            solid: Vec::new(),
            cut_out: Vec::new(),
        }
    }
}

impl DoomTable {
    /// Frees everything: the table is gone, or the GPU's memory is.
    pub fn clear(&mut self, renderer: &mut Renderer) {
        if let Some(mut model) = self.model.take() {
            model.free(renderer);
        }
        for (_, picture) in self.pictures.drain() {
            if let Picture::Ready { slot, .. } = picture {
                renderer.free_texture(slot);
            }
        }
        for record in self.records.drain(..) {
            renderer.records.free(record);
        }
        if let Some(quad) = self.quad.take() {
            renderer.free_mesh(quad);
        }
        // (what its threads still work on goes with the channel)
        *self = Self::default();
    }

    /// The renderer could not stage the texels of these slots: those of the
    /// table are drawn again, and leave `lost`.
    pub fn texture_lost(&mut self, lost: &mut Vec<u32>, renderer: &mut Renderer) {
        self.pictures.retain(|_, picture| match picture {
            Picture::Ready { slot, .. } if lost.contains(slot) => {
                lost.retain(|s| s != slot);
                renderer.free_texture(*slot);
                false
            }
            _ => true,
        });
    }

    /// The measures of the level shown, once its model is there.
    pub fn extent(&self, level: &str) -> Option<Extent> {
        self.model.as_ref().filter(|m| m.name == level).map(|m| m.extent)
    }

    /// Draws nothing this frame, and keeps what was read.
    pub fn hide(&mut self) {
        self.solid.clear();
        self.cut_out.clear();
    }

    /// The draws of this frame; `None` frees the table.
    pub fn update(&mut self, renderer: &mut Renderer, stage: Option<&Stage>) {
        self.hide();
        let Some(stage) = stage else {
            if !self.file.as_os_str().is_empty() {
                self.clear(renderer);
            }
            return;
        };
        if self.file != stage.file {
            self.clear(renderer);
            self.file = stage.file.to_owned();
            let path = self.file.clone();
            self.reading = Reading::start(move || read_source(&path));
        }
        match self.reading.take() {
            Some(Ok(source)) => self.source = Some(Arc::new(source)),
            Some(Err(error)) => {
                log::warn!("doom: no table: {error}");
                self.reading = Reading::Failed;
            }
            None => {}
        }
        let Some(source) = self.source.clone() else { return };
        self.follow(renderer, &source, stage);
        self.take_pictures(renderer);
        self.draw_level(renderer, &source, stage);
        self.draw_things(renderer, &source, stage);
    }

    /// The model of the level the game is in, with its doors and its lifts
    /// where they are now.
    fn follow(&mut self, renderer: &mut Renderer, source: &Arc<Source>, stage: &Stage) {
        if let Some((name, built)) = self.building.take() {
            match built {
                Some(built) => {
                    if let Some(mut old) = self.model.take() {
                        old.free(renderer);
                    }
                    log::info!(
                        "doom: {name} on the table, {} sectors, {} corners",
                        built.parts.len(),
                        built.parts.iter().map(|p| p.1.len()).sum::<usize>()
                    );
                    let since = Instant::now();
                    self.model = Some(Model::new(renderer, built));
                    log::debug!("doom: given to the GPU in {:.1} ms", since.elapsed().as_secs_f32() * 1000.0);
                }
                None => {
                    log::warn!("doom: {name} cannot be shown on the table");
                    self.refused = Some(name);
                    if let Some(mut old) = self.model.take() {
                        old.free(renderer);
                    }
                }
            }
        }
        match &mut self.model {
            // (a saved game of the same level may go deeper than its slab)
            Some(model) if model.name == stage.level && model::underside(stage.now) >= model.extent.under - SLAB => {
                model.complete(renderer, source);
                if Arc::ptr_eq(&model.shown, stage.now) {
                    return;
                }
                let changed = model::changed(&model.level, &model.shown, stage.now);
                for sector in changed {
                    model.remake(renderer, source, stage.now, sector);
                }
                model.shown = stage.now.clone();
            }
            _ => {
                if matches!(self.building, Reading::Wanted) && self.refused.as_deref() != Some(stage.level) {
                    let (source, name, moving) = (source.clone(), stage.level.to_owned(), stage.now.clone());
                    self.building = Reading::start(move || {
                        let built = caught(|| build(&source, &name, &moving)).flatten();
                        (name, built)
                    });
                }
            }
        }
    }

    fn take_pictures(&mut self, renderer: &mut Renderer) {
        for (image, drawn) in self.arrived.1.try_iter().take(UPLOADS) {
            let Some(drawn) = drawn else {
                log::debug!("doom: {image:?} cannot be drawn");
                self.pictures.insert(image, Picture::Broken);
                continue;
            };
            let ready = {
                let levels: Vec<MipLevel> = drawn
                    .mips
                    .iter()
                    .map(|(width, height, data)| MipLevel {
                        width: *width,
                        height: *height,
                        data,
                    })
                    .collect();
                renderer.create_texture(&levels).map_or_else(
                    || Picture::Refused(Instant::now()),
                    |slot| Picture::Ready {
                        slot,
                        size: drawn.size,
                        foot: drawn.foot,
                    },
                )
            };
            self.pictures.insert(image, ready);
        }
    }

    /// A picture, asked for the first time it is needed.
    fn picture(&mut self, source: &Arc<Source>, image: Image) -> Option<(u32, Vec2, Vec2)> {
        match self.pictures.get(&image) {
            Some(Picture::Ready { slot, size, foot }) => return Some((*slot, *size, *foot)),
            Some(Picture::Refused(since)) if since.elapsed() > RETRY => {}
            Some(Picture::Loading | Picture::Broken | Picture::Refused(_)) => return None,
            None => {}
        }
        self.pictures.insert(image, Picture::Loading);
        let (source, send) = (source.clone(), self.arrived.0.clone());
        rayon::spawn(move || {
            let _ = send.send((image, caught(|| draw(&source, image)).flatten()));
        });
        None
    }

    fn draw_level(&mut self, renderer: &mut Renderer, source: &Arc<Source>, stage: &Stage) {
        // (the last level stays until the next one is made)
        let Some(mut model) = self.model.take() else { return };
        let to_world = model.extent.to_world(&stage.place);
        // its vertices are around its middle
        let at = to_world * Mat4::from_translation(model.extent.middle.extend(0.0));
        if at != model.at {
            model.at = at;
            model.places = model.places.wrapping_add(1);
        }
        let scale = model.extent.scale(&stage.place);
        let now_shown = |pairs: &[(u16, u16)], number: u16| pairs.iter().find(|p| p.0 == number).map(|p| p.1);
        for (index, sector) in model.sectors.iter_mut().enumerate() {
            let Some(mesh) = sector.mesh else { continue };
            let light = model.shown.sectors.get(index).map_or(255, |s| s.light);
            let light = light.saturating_add(16 * model.shown.flash);
            let center = at.transform_point3(sector.center);
            let radius = sector.radius * scale;
            for face in &mut sector.faces {
                let (image, moved) = match face.group.cover {
                    Cover::Plain => (None, None),
                    Cover::Flat(n) => (Some(Image::Flat(n)), now_shown(&stage.now.flats, n).map(Image::Flat)),
                    Cover::Texture(n) | Cover::Grate(n) => (Some(Image::Texture(n)), now_shown(&stage.now.textures, n).map(Image::Texture)),
                };
                let slot = match image {
                    None => aurora_render::textures::WHITE,
                    // an animation: the picture it starts from until the
                    // next one is there
                    Some(image) => {
                        let moved = moved.and_then(|image| self.picture(source, image));
                        let Some((slot, ..)) = moved.or_else(|| self.picture(source, image)) else {
                            continue;
                        };
                        slot
                    }
                };
                let says = (slot, light, model.places);
                let cut_out = matches!(face.group.cover, Cover::Grate(_));
                let record = match face.record {
                    Some(record) if face.said == Some(says) => record,
                    old => {
                        let mut new = if image.is_some() {
                            record(at, slot, brightness(light, 0))
                        } else {
                            plain_record(at)
                        };
                        if cut_out {
                            new.flags[0] |= flags::ALPHA_MASK;
                        }
                        face.said = Some(says);
                        match old {
                            Some(old) => {
                                renderer.records.set(old, new);
                                old
                            }
                            None => *face.record.insert(renderer.records.alloc(new)),
                        }
                    }
                };
                let cmd = DrawCmd {
                    index_count: face.group.indices.end - face.group.indices.start,
                    first_index: mesh.index_offset + face.group.indices.start,
                    base_vertex: mesh.vertex_offset as i32,
                    record,
                    bounds: [0.0; 4],
                }
                .with_bounds(center, radius);
                let list = if cut_out { &mut self.cut_out } else { &mut self.solid };
                list.push((cmd, center, radius));
            }
        }
        if let Some(mesh) = model.slab {
            let new = plain_record(at);
            let record = match model.slab_record {
                Some(record) => {
                    renderer.records.set(record, new);
                    record
                }
                None => *model.slab_record.insert(renderer.records.alloc(new)),
            };
            let radius = model.extent.half.length() * scale;
            let cmd = DrawCmd {
                index_count: mesh.index_count,
                first_index: mesh.index_offset,
                base_vertex: mesh.vertex_offset as i32,
                record,
                bounds: [0.0; 4],
            }
            .with_bounds(stage.place.center, radius);
            self.solid.push((cmd, stage.place.center, radius));
        }
        self.model = Some(model);
    }

    fn draw_things(&mut self, renderer: &mut Renderer, source: &Arc<Source>, stage: &Stage) {
        let Some(extent) = self.extent(stage.level) else { return };
        let quad = match self.quad {
            Some(quad) => quad,
            None => {
                let corners = [(-0.5, 0.0), (0.5, 0.0), (0.5, 1.0), (-0.5, 1.0)]
                    .map(|(x, y): (f32, f32)| Vertex::new([x, y, 0.0], [0.0, 1.0, 0.0], [x + 0.5, y]));
                let Some(quad) = renderer.upload_mesh(&corners, &[0, 1, 2, 0, 2, 3]) else {
                    return;
                };
                *self.quad.insert(quad)
            }
        };
        let to_world = extent.to_world(&stage.place);
        let eye = to_world.inverse().transform_point3(stage.eye);
        let scale = extent.scale(&stage.place);
        let before: HashMap<u32, &Thing> = stage.before.things.iter().map(|t| (t.id, t)).collect();
        let mut used = 0;
        for thing in &stage.now.things {
            let at = between(thing, before.get(&thing.id).copied(), stage.between);
            let seen = side(thing.angle, (eye - at).truncate());
            let Some(facing) = source.art.facing(thing.sprite, thing.frame, seen) else {
                continue;
            };
            let Some((slot, size, mut foot)) = self.picture(source, Image::Sprite(facing.lump)) else {
                continue;
            };
            if thing.on_floor {
                // the game draws some a little through the floor
                foot.y = foot.y.max(size.y - MARGIN as f32 / TEXELS as f32);
            }
            let model = to_world * standing(at, eye, size, foot, facing.mirrored);
            let light = if thing.bright {
                1.15
            } else {
                let sector = stage.now.sectors.get(thing.sector as usize);
                brightness(sector.map_or(255, |s| s.light), stage.now.flash)
            };
            let mut new = record(model, slot, if thing.shadow { light * 0.12 } else { light });
            new.flags[0] |= flags::ALPHA_MASK;
            if facing.mirrored {
                new.uv_st = [-1.0, 1.0, 1.0, 0.0];
                new.spec_color = [-1.0, 1.0, 1.0, 0.0];
            }
            let slot = match self.records.get(used) {
                Some(slot) => {
                    renderer.records.set(*slot, new);
                    *slot
                }
                None => {
                    let slot = renderer.records.alloc(new);
                    self.records.push(slot);
                    slot
                }
            };
            used += 1;
            let center = model.transform_point3(Vec3::new(0.0, 0.5, 0.0));
            let radius = size.length() * 0.5 * scale;
            let cmd = DrawCmd {
                index_count: quad.index_count,
                first_index: quad.index_offset,
                base_vertex: quad.vertex_offset as i32,
                record: slot,
                bounds: [0.0; 4],
            }
            .with_bounds(center, radius);
            self.cut_out.push((cmd, center, radius));
        }
        // (a level has many things for a moment only: their records stay)
    }

    /// Adds the table to the frame's lists, once the world's are built.
    pub fn append(&self, lists: &mut DrawLists) {
        for (draws, alpha) in [(&self.solid, false), (&self.cut_out, true)] {
            for (cmd, center, radius) in draws {
                if alpha {
                    lists.mask.push(*cmd);
                } else {
                    lists.opaque.push(*cmd);
                }
                lists.shadow_casters.push(ShadowCaster {
                    cmd: *cmd,
                    center: *center,
                    radius: *radius,
                    alpha,
                    two_sided: alpha,
                });
            }
        }
    }
}

/// The marine's place and the way they look, in the world: what the camera
/// follows.
pub fn player(extent: &Extent, place: &Place, now: &Moving, before: &Moving, t: f32) -> (Vec3, f32) {
    let (from, to) = (Vec3::from_array(before.player), Vec3::from_array(now.player));
    let at = if from.distance(to) < JUMP { from.lerp(to, t) } else { to };
    let world: Vec4 = extent.to_world(place) * at.extend(1.0);
    (world.truncate(), now.player_angle + place.turn)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::{FRAC_PI_2, PI};

    fn extent() -> Extent {
        Extent {
            middle: Vec2::new(1000.0, -500.0),
            half: Vec2::new(2000.0, 800.0),
            under: -64.0,
        }
    }

    #[test]
    fn the_level_stands_on_the_ground_at_its_size() {
        let place = Place {
            center: Vec3::new(128.0, 64.0, 22.0),
            turn: FRAC_PI_2,
            size: 4.0,
        };
        let to_world = extent().to_world(&place);
        let middle = to_world.transform_point3(Vec3::new(1000.0, -500.0, -64.0 - SLAB));
        assert!(middle.abs_diff_eq(place.center, 1e-3), "{middle}");
        // its east goes north after a quarter of a turn
        let east = to_world.transform_point3(Vec3::new(3000.0, -500.0, -64.0 - SLAB));
        assert!(east.abs_diff_eq(place.center + Vec3::Y * 2.0, 1e-3), "{east}");
    }

    #[test]
    fn a_thing_shows_the_side_turned_to_the_eye() {
        // looking east, seen from the east: its front
        assert_eq!(side(0.0, Vec2::X), 0);
        assert_eq!(side(0.3, Vec2::X), 0);
        assert_eq!(side(0.0, Vec2::Y), 2);
        assert_eq!(side(0.0, Vec2::NEG_X), 4);
        assert_eq!(side(PI, Vec2::X), 4);
        assert_eq!(side(-3.0 * PI, Vec2::NEG_Y), 2);
    }

    #[test]
    fn a_things_picture_stands_on_its_feet_and_faces_the_eye() {
        let at = Vec3::new(100.0, 200.0, 8.0);
        let (size, foot) = (Vec2::new(41.0, 57.0), Vec2::new(20.0, 56.0));
        for mirrored in [false, true] {
            for eye in [at + Vec3::new(300.0, 0.0, 300.0), at + Vec3::new(0.0, -300.0, 0.0)] {
                let quad = standing(at, eye, size, foot, mirrored);
                // the point of the picture its offsets name: (20, 56) from
                // its left and its top, past the margin when it is mirrored
                let across = if mirrored { 21.0 / 41.0 } else { 20.0 / 41.0 };
                let feet = quad.transform_point3(Vec3::new(across - 0.5, 1.0 - 56.0 / 57.0, 0.0));
                assert!(feet.abs_diff_eq(at, 0.01), "{mirrored} {feet}");
                assert!(quad.transform_vector3(Vec3::Z).dot(eye - at) > 0.0, "its front is towards the eye");
            }
        }
    }

    #[test]
    fn a_thing_glides_between_tics_unless_it_is_teleported() {
        let thing = |x: f32| Thing {
            position: [x, 0.0, 0.0],
            ..Default::default()
        };
        assert_eq!(between(&thing(10.0), Some(&thing(0.0)), 0.5).x, 5.0);
        assert_eq!(between(&thing(1000.0), Some(&thing(0.0)), 0.5).x, 1000.0);
        assert_eq!(between(&thing(10.0), None, 0.5).x, 10.0);
    }

    #[test]
    fn the_slab_is_seen_from_outside() {
        let (corners, indices) = slab(&extent());
        assert_eq!((corners.len(), indices.len()), (20, 30));
        for t in indices.as_chunks::<3>().0 {
            let [a, b, c] = t.map(|i| Vec3::from_array(corners[usize::from(i)].pos));
            let normal = corners[usize::from(t[0])].normal;
            let normal = Vec3::new(normal[0].into(), normal[1].into(), normal[2].into());
            assert!((b - a).cross(c - a).dot(normal) > 0.0);
        }
    }

    #[test]
    fn the_dark_places_stay_dark() {
        assert!(brightness(0, 0) < 0.1 && brightness(255, 0) > 0.99);
        assert!(brightness(96, 0) < brightness(96, 1), "a shot lights them");
    }
}
