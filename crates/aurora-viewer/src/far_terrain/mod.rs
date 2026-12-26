//! Far terrain (Preferences › Graphics, Aurora's own, off by default):
//! distant land past the draw distance, where Firestorm shows fog.
//!
//! Standard data only, drawn on this viewer alone: the regions around come
//! from the world map (MapBlockRequest, `WorldMap::want_around`), their
//! pictures from the grid's map server (tiles.rs), their heights from the
//! land received when they were visited (heights.rs), and what stands on
//! them from what was drawn then (survey.rs, objects.rs); a region never visited
//! is a plane at sea level. tree.rs chooses the patches, build.rs makes them
//! in the background, `aurora_render::far_terrain` draws them. It keeps no
//! region alive and takes no part in the picking.

mod build;
mod heights;
pub mod objects;
pub mod saved;
pub mod survey;
pub mod tiles;
pub mod tree;

pub use heights::{Cell, RegionHeights, SAMPLES, STEP};

use crate::world::World;
use aurora_render::curvature::horizon_distance;
use aurora_render::far_objects::{FarModel, FarModelDraw};
use aurora_render::far_survey::Picture;
use aurora_render::far_terrain::{FarDraw, FarFrame, FarPatch, RealLand};
use build::{Job, Known};
use glam::Vec3;
use heights::Store;
use objects::{Found, Looks, RegionObjects};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};
use survey::{Place, RegionSurvey, Rounds, Square};
use tiles::{Pixels, TileSource};
use tree::Key;

/// Past this many times the draw distance, what is not on the real terrain
/// (drawn whole, `Scene::build_lists`) is the far one's, a crossfade before.
const PAST: f32 = 1.5;
/// The blocks' crossfade's width (m), at most.
const BAND: f32 = 64.0;
/// The land's chunks of a 256 m region, along a side.
const CHUNKS: u32 = 8;
/// Patches made at once.
const JOBS: usize = 6;
/// Patches looked at each frame to find those.
const TRIES: usize = 24;
/// The camera moves that far (m) before the patches are chosen again.
const MOVE: f32 = 12.0;
/// The regions' land is looked over this often, and kept once it has been
/// still that long.
const LOOK: Duration = Duration::from_secs(1);
const STILL: Duration = Duration::from_secs(4);
/// A picture the map server did not have is asked again after this long.
const RETRY: Duration = Duration::from_secs(600);
/// A patch unused that long is let go.
const UNUSED: Duration = Duration::from_secs(60);
/// The height (m) over the sea of the land looked for past the horizon of a
/// curved planet.
const LAND_OVER_HORIZON: f32 = 40.0;

/// The setting for this launch: `AURORA_FAR_TERRAIN` (km, or 0 for off)
/// over Preferences, which it leaves as they are. Metres; None: off.
pub fn wanted(settings: &crate::settings::Settings) -> Option<f32> {
    static FORCED: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    let forced = *FORCED.get_or_init(|| {
        let value = std::env::var("AURORA_FAR_TERRAIN").ok();
        value
            .as_deref()
            .and_then(forced_km)
            .or_else(|| crate::demo::far_terrain::scenario().map(|s| s.distance_km))
    });
    let km = match forced {
        Some(km) => km,
        None if settings.far_terrain => settings.far_terrain_km,
        None => 0.0,
    };
    (km > 0.0).then_some(km * 1000.0)
}

/// Whether the regions' objects are shown: `AURORA_FAR_OBJECTS` (1 or 0)
/// over Preferences, for this launch.
pub fn objects_wanted(settings: &crate::settings::Settings) -> bool {
    static FORCED: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    let forced = FORCED.get_or_init(|| match std::env::var("AURORA_FAR_OBJECTS").ok()?.trim() {
        "1" => Some(true),
        "0" => Some(false),
        other => {
            log::warn!("AURORA_FAR_OBJECTS={other}: 1 or 0, Preferences decide");
            None
        }
    });
    forced.unwrap_or(settings.far_objects)
}

fn forced_km(value: &str) -> Option<f32> {
    let km = value.trim().parse::<f32>().ok().filter(|v| v.is_finite())?;
    Some(if km <= 0.0 {
        0.0
    } else {
        km.clamp(*crate::settings::FAR_TERRAIN_KM.start(), *crate::settings::FAR_TERRAIN_KM.end())
    })
}

/// What a frame needs to know.
pub struct Input<'a> {
    pub eye: Vec3,
    /// The setting (m).
    pub distance: f32,
    /// The draw distance now, while it is still stepping up too (m).
    pub draw_distance: f32,
    /// Planet curvature's radius (m).
    pub radius: Option<f32>,
    /// The grid's name for what is kept, None when it is not known.
    pub grid: Option<&'a str>,
    /// Whether what is seen now may be kept under that name (`grid_sure`):
    /// the land, the surveys and the objects.
    pub keep: bool,
    /// Whether the regions' objects are shown, and how much of them.
    pub objects: bool,
    pub limits: objects::Limits,
    /// The last frame's length (s).
    pub dt: f32,
    /// How much nearer than the draw distance the light objects show (m;
    /// `FarFrame::objects_lead`).
    pub objects_lead: f32,
    /// Whether to survey the land around, and nothing is left to build there.
    pub survey: bool,
    pub quiet: bool,
}

/// What the region we are on has said of its grid, on OpenSim.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridSaid {
    /// Its SimulatorFeatures came.
    pub features: bool,
    /// They name its grid (GridURL).
    pub named: bool,
    /// A region of this session named its grid.
    pub named_before: bool,
}

/// Whether what is seen now may be kept under the grid's name. On Second
/// Life (None), always. On OpenSim the name comes from the region's
/// SimulatorFeatures, a moment after it is reached, and is the login grid's
/// until then: nothing is kept before they come, or the land of a Hypergrid
/// visit would be kept as the login grid's. Once a region of the session
/// named its grid, one that names none is not kept either: it may be on a
/// grid reached by Hypergrid that does not say so.
pub fn grid_sure(said: Option<GridSaid>) -> bool {
    said.is_none_or(|s| s.features && (s.named || !s.named_before))
}

/// How far the far terrain goes (m): the setting, and on a curved planet no
/// farther than what stands over the horizon.
fn reach(distance: f32, eye: f32, water: f32, radius: Option<f32>) -> f32 {
    match radius {
        Some(r) => distance.min(horizon_distance((eye - water).max(2.0), r) + horizon_distance(LAND_OVER_HORIZON, r)),
        None => distance,
    }
}

/// `FarFrame::start` and `band`, all of it past the draw distance itself.
fn seam(draw_distance: f32) -> (f32, f32) {
    let past = draw_distance * PAST;
    let band = BAND.min((past - draw_distance) * 0.5);
    (past - band, band)
}

/// One patch's life.
struct Node {
    patch: Option<Arc<FarPatch>>,
    /// The heights' generation it was last looked at for, and what it was
    /// made from.
    looked: u64,
    made_from: Option<u64>,
    building: bool,
    /// Its picture, between its coming and the patch made from it.
    pixels: Option<Arc<Pixels>>,
    asked: bool,
    /// The map server has no picture of it (since when).
    missing: Option<Instant>,
    used: Instant,
}

/// What a patch made in the background answers: its key, the mark of the
/// regions it was made from, the patch.
type Made = (u64, Key, u64, Option<FarPatch>);

/// A region's objects as they are drawn: what they were made from (its
/// address), and nothing until they are made.
struct Shown {
    from: Option<Arc<RegionObjects>>,
    making: bool,
    model: Option<Arc<FarModel>>,
}

/// What the background answers about a region's objects.
enum Objects {
    /// What is kept of it from now on.
    Kept(Cell, u64, objects::KeptObjects),
    Model(Cell, Option<FarModel>),
}

/// Far terrain's map and kept heights, read-only, for the clouds' ground
/// map (`FarTerrain::cloud_cells`).
pub struct CloudCells<'a> {
    reach: f32,
    cells: &'a HashSet<Cell>,
    store: &'a heights::Store<RegionHeights>,
}

impl CloudCells<'_> {
    /// What is known of the region at `cell`, `distance_m` from the camera:
    /// open sea where the map shows no region within the reach the patches
    /// were chosen for, its land where it was seen, unknown otherwise
    /// (heights being read, never visited, past the reach). It asks for
    /// nothing: far terrain itself asks for the heights within its reach.
    pub fn known(&self, cell: Cell, distance_m: f32) -> crate::world::cloud_ground::Known {
        use crate::world::cloud_ground::Known;
        if distance_m > self.reach || self.cells.is_empty() {
            return Known::Unknown;
        }
        if !self.cells.contains(&cell) {
            return Known::Sea;
        }
        match self.store.peek(cell) {
            Some(h) => Known::Land(h),
            None => Known::Unknown,
        }
    }
}

pub struct FarTerrain {
    store: Store<RegionHeights>,
    /// What was seen of the regions from above, and the rounds made for it.
    surveys: Store<RegionSurvey>,
    rounds: Rounds,
    /// The square to survey with the next frame, where its pictures come,
    /// and those that came.
    to_survey: Option<(u64, Place)>,
    pictures: (std::sync::mpsc::Sender<Picture>, std::sync::mpsc::Receiver<Picture>),
    came: Vec<(Place, Picture)>,
    added: (
        crossbeam_channel::Sender<(u64, Place, Option<RegionSurvey>)>,
        crossbeam_channel::Receiver<(u64, Place, Option<RegionSurvey>)>,
    ),
    adding: bool,
    /// The regions' objects (objects.rs): whether they are shown, what is
    /// kept of them, those drawn.
    with_objects: bool,
    objects: Store<RegionObjects>,
    looks: Looks,
    to_look: Option<Cell>,
    /// The region being looked at, the marks of those whose look was whole,
    /// and the frames' length lately (s).
    look: Option<objects::Look>,
    marks: HashMap<Cell, u64>,
    pace: f32,
    looking: bool,
    worker: Worker,
    shown: HashMap<Cell, Shown>,
    models: Arc<Vec<FarModelDraw>>,
    models_for: Option<Instant>,
    /// The agent region's place the models were placed from: another one
    /// (a crossing, a teleport) places them again at once.
    models_at: Option<(u32, u32)>,
    objects_made: (
        crossbeam_channel::Sender<(u64, Objects)>,
        crossbeam_channel::Receiver<(u64, Objects)>,
    ),
    tiles: Option<Box<dyn TileSource>>,
    /// The map server `tiles` asks.
    server: String,
    nodes: HashMap<Key, Node>,
    /// The regions known, and every patch that has one.
    cells: HashSet<Cell>,
    with_land: HashSet<Key>,
    map_generation: Option<u64>,
    /// The patches with real land.
    real: HashSet<Key>,
    real_mark: Option<u64>,
    /// The chunks of real terrain.
    land: HashMap<Cell, [u32; 2]>,
    /// The same as a frame is told.
    real_land: Arc<Vec<RealLand>>,
    /// The sea level the patches were made for (m).
    water: f32,
    /// The area's sea level last found, and what it was found for (the
    /// heights' generation, the region, the reach, the agent region's water
    /// in cm): found again only when one of them changes.
    sea: Option<((u64, Cell, u32, i32), Option<f32>)>,
    draws: Arc<Vec<FarDraw>>,
    /// What `draws` were chosen for.
    chosen: Option<Chosen>,
    /// The land received of each region: its revision, since when.
    seen: HashMap<Cell, (u64, Instant, bool)>,
    looked: Option<Instant>,
    next_id: u64,
    /// Raised when everything starts over: patches made before are dropped.
    epoch: u64,
    jobs: usize,
    tx: crossbeam_channel::Sender<Made>,
    rx: crossbeam_channel::Receiver<Made>,
    /// When the patches were last chosen: those it uses have this time.
    last_choice: Option<Instant>,
    /// Where `make` starts looking.
    turn: usize,
    /// The longest choice since the last log line.
    longest: Duration,
    logged: Option<Instant>,
}

#[derive(Clone, Copy, PartialEq)]
struct Chosen {
    eye: Vec3,
    origin: (u32, u32),
    reach: f32,
    /// The draw distance.
    objects: f32,
    real: Option<u64>,
    map: u64,
}

impl Chosen {
    /// Whether `now` asks for another choice.
    fn stale(&self, now: &Chosen) -> bool {
        self.eye.distance(now.eye) > MOVE
            || (self.objects - now.objects).abs() > 1.0
            || (self.reach - now.reach).abs() > 64.0
            || (self.origin, self.real, self.map) != (now.origin, now.real, now.map)
    }
}

impl FarTerrain {
    /// `dir`: the cache store, None keeps nothing on the disk (the demo).
    pub fn new(dir: Option<std::path::PathBuf>) -> FarTerrain {
        let (tx, rx) = crossbeam_channel::unbounded();
        FarTerrain {
            store: Store::new(dir.clone()),
            surveys: Store::new(dir.clone()),
            with_objects: false,
            objects: Store::new(dir),
            looks: Looks::default(),
            to_look: None,
            look: None,
            marks: HashMap::new(),
            pace: 0.0,
            looking: false,
            worker: Worker::default(),
            shown: HashMap::new(),
            models: Arc::default(),
            models_for: None,
            models_at: None,
            objects_made: crossbeam_channel::unbounded(),
            rounds: Rounds::default(),
            to_survey: None,
            pictures: std::sync::mpsc::channel(),
            came: Vec::new(),
            added: crossbeam_channel::unbounded(),
            adding: false,
            tiles: None,
            server: String::new(),
            nodes: HashMap::new(),
            cells: HashSet::new(),
            with_land: HashSet::new(),
            map_generation: None,
            real: HashSet::new(),
            real_mark: None,
            land: HashMap::new(),
            real_land: Arc::default(),
            water: 0.0,
            sea: None,
            draws: Arc::default(),
            chosen: None,
            seen: HashMap::new(),
            looked: None,
            next_id: 1,
            epoch: 0,
            jobs: 0,
            tx,
            rx,
            last_choice: None,
            turn: 0,
            longest: Duration::ZERO,
            logged: None,
        }
    }

    /// The pictures come from the map server at `base_url`.
    pub fn map_server(&mut self, base_url: &str, rt: &tokio::runtime::Handle, http: impl FnOnce() -> reqwest::Client) {
        let mut url = base_url.trim().to_owned();
        if url.is_empty() {
            return;
        }
        if !url.ends_with('/') {
            url.push('/');
        }
        if self.tiles.is_none() || self.server != url {
            self.start_over();
            self.tiles = Some(Box::new(tiles::MapServer::new(&url, rt, http())));
            self.server = url;
        }
    }

    /// The pictures come from `source` (the demo's).
    pub fn set_tiles(&mut self, source: Box<dyn TileSource>) {
        self.tiles = Some(source);
    }

    /// Seed a region's heights (the demo's).
    pub fn put_heights(&mut self, cell: Cell, heights: RegionHeights) {
        self.store.put(cell, heights);
    }

    /// Seed what was seen of a region (the demo's).
    pub fn put_survey(&mut self, cell: Cell, survey: RegionSurvey) {
        self.surveys.put(cell, survey);
    }

    /// The square to survey now (its number and place), and where to send
    /// its pictures: the caller draws it with this frame.
    pub fn take_survey(&mut self) -> Option<(u64, Place, std::sync::mpsc::Sender<Picture>)> {
        let (tag, place) = self.to_survey.take()?;
        Some((tag, place, self.pictures.0.clone()))
    }

    /// Changes when anything kept of a region does.
    fn generation(&self) -> u64 {
        self.store.generation + self.surveys.generation + self.objects.generation
    }

    /// Seed a region's objects (the demo's).
    pub fn put_objects(&mut self, cell: Cell, objects: RegionObjects) {
        self.objects.put(cell, objects);
    }

    /// The region whose objects to look at now: the caller answers with
    /// `looked`.
    pub fn take_look(&mut self) -> Option<Cell> {
        self.to_look.take()
    }

    /// What was found of a region, made into what is kept on a thread of its
    /// own (it reads textures and simplifies meshes: too long for the pool
    /// the frames are made with).
    pub fn looked(&mut self, cell: Cell, found: Found) {
        if self.marks.get(&cell) == Some(&found.mark) {
            // (as it was the last time: nothing to make)
            self.looks.found(cell, false);
            return;
        }
        let Some(old) = self.objects.get(cell) else {
            self.looks.later(cell);
            return;
        };
        let (tx, epoch, seen) = (self.objects_made.0.clone(), self.epoch, unix_now());
        self.looking = self.worker.run(move || {
            let mark = found.mark;
            let kept = found.keep(old.as_deref(), seen);
            let _ = tx.send((epoch, Objects::Kept(cell, mark, kept)));
        });
    }

    /// The look under way, to go on with it; none of a region that left.
    pub fn look_on(&mut self) -> Option<objects::Look> {
        let look = self.look.take()?;
        if self.with_objects && self.land.contains_key(&look.cell) {
            return Some(look);
        }
        self.looks.later(look.cell);
        None
    }

    /// It goes on with the next frame.
    pub fn look_next(&mut self, look: objects::Look) {
        self.look = Some(look);
    }

    /// It could not be done: later.
    pub fn look_lost(&mut self, cell: Cell) {
        self.looks.later(cell);
    }

    /// How long a frame may look (nothing to spare: less).
    pub fn look_time(&self) -> Duration {
        Duration::from_micros(if self.pace > objects::SLOW { 120 } else { 250 })
    }

    /// The light objects of the regions around: those kept read and made
    /// into meshes in the background, those of the regions there are looked
    /// at again now and then.
    fn follow_objects(&mut self, input: &Input, origin: (u32, u32), global: (f64, f64), now: Instant) {
        while let Ok((epoch, made)) = self.objects_made.1.try_recv() {
            if let Objects::Kept(..) = made {
                self.looking = false;
            }
            if epoch != self.epoch {
                continue;
            }
            match made {
                Objects::Kept(cell, mark, objects::KeptObjects { objects: kept, whole }) => {
                    if whole {
                        self.marks.insert(cell, mark);
                    } else {
                        self.marks.remove(&cell);
                    }
                    let old = self.objects.get(cell).flatten();
                    let nothing = kept.objects.is_empty() && old.is_none();
                    let changed = !nothing && !old.is_some_and(|old| heights::Kept::same(&*old, &kept));
                    self.looks.found(cell, changed);
                    if changed {
                        log::debug!("far objects: {} kept of {cell:?}", kept.objects.len());
                        self.objects.put(cell, kept);
                    }
                }
                Objects::Model(cell, model) => {
                    if let Some(shown) = self.shown.get_mut(&cell) {
                        shown.making = false;
                        shown.model = model.map(Arc::new);
                        self.models_for = None;
                    }
                }
            }
        }
        if self.with_objects != input.objects {
            self.with_objects = input.objects;
            // (the blocks come or go)
            self.objects.generation += 1;
            self.models_for = None;
            self.shown.clear();
        }
        if !self.with_objects {
            if !self.models.is_empty() {
                self.models = Arc::default();
            }
            return;
        }
        // (the frames' length over the last second or so)
        self.pace += (input.dt.min(0.5) - self.pace) * (input.dt.min(0.5) * 1.5).min(1.0);
        if input.survey && !self.looking && self.to_look.is_none() && self.look.is_none() {
            self.to_look = self
                .looks
                .next(
                    self.land.keys().copied(),
                    global,
                    input.draw_distance,
                    self.pace > objects::SLOW,
                    now,
                )
                // (read now, for when it has been looked at)
                .filter(|cell| self.objects.get(*cell).is_some() || self.looks.later(*cell));
        }
        if self.models_at == Some(origin) && self.models_for.is_some_and(|t| now.duration_since(t) < Duration::from_millis(500)) {
            return;
        }
        self.models_for = Some(now);
        self.models_at = Some(origin);
        // (no farther than the land itself goes)
        let reach = input.limits.reach.min(input.distance);
        let around = (reach / 256.0) as i64 + 1;
        let home = ((global.0 / 256.0) as i64, (global.1 / 256.0) as i64);
        let mut near: Vec<(f64, Cell)> = (-around..=around)
            .flat_map(|dy| (-around..=around).map(move |dx| (dx, dy)))
            .filter_map(|(dx, dy)| Some((u32::try_from(home.0 + dx).ok()?, u32::try_from(home.1 + dy).ok()?)))
            .filter(|cell| self.cells.contains(cell) || self.land.contains_key(cell))
            .map(|cell| (objects::away(cell, global), cell))
            .filter(|(d, _)| *d < f64::from(reach))
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut models = Vec::new();
        let mut kept = HashSet::new();
        for (_, cell) in near {
            let Some(Some(objects)) = self.objects.get(cell) else { continue };
            if kept.len() >= input.limits.regions {
                break;
            }
            kept.insert(cell);
            let shown = self.shown.entry(cell).or_insert(Shown {
                from: None,
                making: false,
                model: None,
            });
            if !shown.making && !shown.from.as_ref().is_some_and(|f| Arc::ptr_eq(f, &objects)) {
                shown.from = Some(objects.clone());
                shown.making = true;
                let (tx, epoch, id) = (self.objects_made.0.clone(), self.epoch, self.next_id);
                self.next_id += 1;
                // (not on the pool the frames are made with)
                if !self.worker.run(move || {
                    let _ = tx.send((epoch, Objects::Model(cell, objects.model(id))));
                }) {
                    shown.making = false;
                    shown.from = None;
                }
            }
            if let Some(model) = &shown.model {
                models.push(FarModelDraw {
                    model: model.clone(),
                    origin: Key {
                        level: 1,
                        x: cell.0,
                        y: cell.1,
                    }
                    .corner(origin),
                    loaded: self.land.contains_key(&cell),
                });
            }
        }
        self.shown.retain(|cell, _| kept.contains(cell));
        self.models = Arc::new(models);
    }

    /// The land around, seen from above a square at a time, and what came of
    /// the squares asked before.
    fn survey(&mut self, input: &Input, global: (f64, f64), water: f32, now: Instant) {
        while let Ok(picture) = self.pictures.1.try_recv() {
            if let Some(place) = self.rounds.back(picture.tag, now) {
                self.came.push((place, picture));
            }
        }
        while let Ok((epoch, place, survey)) = self.added.1.try_recv() {
            self.adding = false;
            match survey.filter(|_| epoch == self.epoch) {
                Some(survey) => {
                    crate::demo::far_terrain::dump(place.0, &survey);
                    self.surveys.put(place.0, survey);
                }
                None => self.rounds.put_off(place, now),
            }
        }
        // (one at a time: each adds to what the one before kept)
        if !self.adding
            && let Some((cell, _)) = self.came.first().map(|(place, _)| *place)
            && let Some(old) = self.surveys.get(cell)
        {
            let ((cell, square), picture) = self.came.remove(0);
            let (tx, epoch, seen) = (self.added.0.clone(), self.epoch, unix_now());
            self.adding = self.worker.run(move || {
                let survey = Square::of(&picture).and_then(|new| RegionSurvey::with(old.as_deref(), square, seen, &new));
                let _ = tx.send((epoch, (cell, square), survey));
            });
        }
        if !input.survey {
            return;
        }
        let next = self.rounds.next(&survey::Around {
            now,
            eye: global,
            over_sea: (input.eye.z - water).max(0.0),
            draw_distance: input.draw_distance,
            land: &self.land,
            quiet: input.quiet,
        });
        if let Some((tag, place)) = next {
            // (read now, for when its pictures come)
            let _ = self.surveys.get(place.0);
            self.to_survey = Some((tag, place));
        }
    }

    /// The sea level the far land is drawn against (m): the area's, which
    /// the void water takes too (`scene::water::WaterGpu::void_height`).
    pub fn sea(&self) -> f32 {
        self.water
    }

    /// Another grid, or turned off: nothing of it is kept but the regions'
    /// heights on the disk.
    pub fn start_over(&mut self) {
        self.tiles = None;
        self.nodes.clear();
        self.cells.clear();
        self.with_land.clear();
        self.map_generation = None;
        self.real.clear();
        self.real_mark = None;
        self.land.clear();
        self.real_land = Arc::default();
        self.draws = Arc::default();
        self.chosen = None;
        self.seen.clear();
        self.rounds = Rounds::default();
        self.to_survey = None;
        self.came.clear();
        self.looks = Looks::default();
        self.to_look = None;
        self.look = None;
        self.marks.clear();
        self.shown.clear();
        self.models = Arc::default();
        self.models_for = None;
        self.epoch += 1;
    }

    /// Once a frame while on. None: nothing to draw yet.
    /// A region forgotten (Saved regions › Forget): its files are being
    /// deleted, and what was read of them goes too.
    pub fn forget(&mut self, cell: Cell) {
        self.store.forget(cell);
        self.surveys.forget(cell);
        self.objects.forget(cell);
        // (kept again at the next look and the next land, even unchanged)
        self.marks.remove(&cell);
        self.seen.remove(&cell);
    }

    pub fn update(&mut self, world: &mut World, input: &Input) -> Option<FarFrame> {
        let origin = world.main_origin()?;
        let now = Instant::now();
        self.surveys.set_grid(input.grid.unwrap_or_default());
        self.objects.set_grid(input.grid.unwrap_or_default());
        if self.store.set_grid(input.grid.unwrap_or_default()) {
            // (the pictures' source stays: `map_server` follows the grid)
            let tiles = self.tiles.take();
            self.start_over();
            self.tiles = tiles;
        }
        self.store.update();
        self.surveys.update();
        self.objects.update();
        if input.grid.is_some() && input.keep {
            self.keep_land(world, now);
        }
        let main = world.main_water_height();
        let reach = reach(input.distance, input.eye.z, main, input.radius);
        let (start, band) = seam(input.draw_distance);
        let global = (
            (f64::from(origin.0) + f64::from(input.eye.x)).max(0.0),
            (f64::from(origin.1) + f64::from(input.eye.y)).max(0.0),
        );
        // the area's sea level, not the agent region's: a region with a lake
        // or a dam of its own neither floods nor drains the land around
        let here = ((global.0 / 256.0) as u32, (global.1 / 256.0) as u32);
        let around = (reach / 256.0).ceil().max(4.0) as u32;
        let asked = (self.store.generation, here, around, (main * 100.0).round() as i32);
        let sea = match self.sea {
            Some((at, sea)) if at == asked => sea,
            _ => {
                let sea = self.store.sea_level(here, around, main);
                self.sea = Some((asked, sea));
                sea
            }
        };
        let water = sea.unwrap_or(main);
        if (water - self.water).abs() > 0.05 {
            // (the flat land and the lakes follow)
            self.water = water;
            self.store.generation += 1;
        }
        // (this runs on the loading screen too: nothing is asked of a region
        // the agent has not arrived in)
        if world.movement_complete {
            world.map.want_around(here, reach / 256.0, now);
        }
        self.follow_map(world);
        self.survey(input, global, water, now);
        self.follow_objects(input, origin, global, now);
        let mut changed = self.take_made();
        changed |= self.take_tiles();
        let wanted = Chosen {
            eye: input.eye,
            origin,
            reach,
            objects: input.draw_distance,
            real: self.real_mark,
            map: self.map_generation.unwrap_or_default(),
        };
        if changed || self.chosen.is_none_or(|c| c.stale(&wanted)) {
            self.chosen = Some(wanted);
            self.choose(&wanted, water, now);
            self.longest = self.longest.max(now.elapsed());
        }
        self.make(water);
        self.let_go(now);
        self.log(now);
        // (with no patch left too, where all the land has come: the surveys
        // and the light objects go with the frame)
        Some(FarFrame {
            draws: self.draws.clone(),
            models: self.models.clone(),
            model_pixels: input.limits.pixels,
            land: self.real_land.clone(),
            start,
            objects: input.draw_distance,
            objects_lead: input.objects_lead,
            band,
            reach,
            fade: reach * 0.12,
            water,
            floor: water - 10.0,
            survey: None,
        })
    }

    /// The land of the regions around, kept once it is whole and still
    /// (LayerData: `Region::terrain_revision` counts its patches).
    fn keep_land(&mut self, world: &World, now: Instant) {
        if self.looked.is_some_and(|t| now.duration_since(t) < LOOK) {
            return;
        }
        self.looked = Some(now);
        for (handle, region) in &world.regions {
            let (x, y) = aurora_net::handle_to_origin(*handle);
            let cell = (x / 256, y / 256);
            let revision = region.terrain_revision;
            let entry = self.seen.entry(cell).or_insert((revision, now, false));
            if entry.0 != revision {
                *entry = (revision, now, false);
            }
            if entry.2 || now.duration_since(entry.1) < STILL {
                continue;
            }
            let Some(info) = &region.info else { continue };
            entry.2 = true;
            if let Some(heights) = RegionHeights::of_region(&region.heightmap, info.water_height, unix_now()) {
                self.store.put(cell, heights);
            } else {
                // not whole yet: looked at again when more comes
                entry.2 = region.heightmap.size_x != 256;
            }
        }
        self.seen.retain(|cell, _| {
            world
                .regions
                .contains_key(&aurora_net::origin_to_handle(cell.0 * 256, cell.1 * 256))
        });
    }

    /// The regions of the world map, and the patches that have one.
    fn follow_map(&mut self, world: &World) {
        if self.map_generation == Some(world.map.generation) {
            return;
        }
        self.map_generation = Some(world.map.generation);
        for (&(x, y), sim) in &world.map.sims {
            for dy in 0..(sim.size_y / 256).clamp(1, 16) {
                for dx in 0..(sim.size_x / 256).clamp(1, 16) {
                    if self.cells.insert((x + dx, y + dy)) {
                        for level in 1..=tree::LEVELS {
                            self.with_land.insert(Key::around((x + dx, y + dy), level));
                        }
                    }
                }
            }
        }
    }

    /// What the clouds' ground map (world/cloud_ground.rs) may read of far
    /// terrain, from several threads at once; None before any patch is
    /// chosen.
    pub fn cloud_cells(&self) -> Option<CloudCells<'_>> {
        let chosen = self.chosen?;
        Some(CloudCells {
            reach: chosen.reach,
            cells: &self.cells,
            store: &self.store,
        })
    }

    /// Whether the real terrain is not the one `set_land` was given.
    pub fn land_changed(&self, mark: u64) -> bool {
        self.real_mark != Some(mark)
    }

    /// The chunks of real terrain of each 256 m square (`Scene::land_chunks`),
    /// known by `mark` (`Scene::land_mark`). Their patches are never drawn as
    /// one with their neighbours.
    pub fn set_land(&mut self, mark: u64, land: HashMap<Cell, [u32; 2]>) {
        self.real_mark = Some(mark);
        self.real.clear();
        for &cell in land.keys() {
            for level in 2..=tree::LEVELS {
                self.real.insert(Key::around(cell, level));
            }
        }
        self.land = land;
    }

    fn take_made(&mut self) -> bool {
        let mut changed = false;
        while let Ok((epoch, key, mark, patch)) = self.rx.try_recv() {
            self.jobs = self.jobs.saturating_sub(1);
            if epoch != self.epoch {
                continue;
            }
            if let Some(node) = self.nodes.get_mut(&key) {
                node.building = false;
                node.made_from = Some(mark);
                if let Some(patch) = patch {
                    node.patch = Some(Arc::new(patch));
                    // (its picture is in the patch; read again from the disk
                    // if heights come later)
                    node.pixels = None;
                    node.asked = false;
                    changed = true;
                }
            }
        }
        changed
    }

    fn take_tiles(&mut self) -> bool {
        let mut changed = false;
        for (key, pixels) in self.tiles.as_mut().map(|t| t.poll()).unwrap_or_default() {
            if let Some(node) = self.nodes.get_mut(&key) {
                node.missing = pixels.is_none().then(Instant::now);
                node.pixels = pixels;
                node.made_from = None;
                changed = true;
            }
        }
        changed
    }

    /// Choose the patches again.
    fn choose(&mut self, wanted: &Chosen, water: f32, now: Instant) {
        self.last_choice = Some(now);
        let mut draws = Vec::new();
        for root in tree::roots(wanted.origin, wanted.eye, wanted.reach) {
            self.select(root, wanted, water, now, &mut draws);
        }
        draws.truncate(aurora_render::far_terrain::MAX_PATCHES as usize);
        self.draws = Arc::new(draws);
        let land = self.land.iter().map(|(cell, &real)| RealLand {
            origin: Key::around(*cell, 1).corner(wanted.origin),
            real,
        });
        self.real_land = Arc::new(land.collect());
        // the pictures no choice asks for any more are not fetched
        let nodes = &mut self.nodes;
        if let Some(tiles) = &mut self.tiles {
            let gone = tiles.forget(&|key| nodes.get(&key).is_none_or(|n| n.used != now));
            for key in gone {
                if let Some(node) = nodes.get_mut(&key) {
                    node.asked = false;
                }
            }
        }
    }

    /// Adds what covers `key`; false when something of it is not ready.
    #[allow(clippy::too_many_arguments)]
    fn select(&mut self, key: Key, wanted: &Chosen, water: f32, now: Instant, out: &mut Vec<FarDraw>) -> bool {
        if !self.with_land.contains(&key) {
            return true;
        }
        let distance = key.distance(wanted.origin, wanted.eye, water);
        if distance > wanted.reach {
            return true;
        }
        let near_real = self.real.contains(&key);
        let split = key.level > 1 && (near_real || key.splits(distance));
        // (what is coarse comes first, then what is near: a first picture
        // soon, finer from the camera outwards)
        let rank = distance - key.size() * 4.0;
        if !split {
            if self.want(key, rank, now) {
                self.push(key, wanted, out);
                return true;
            }
            // not there yet: its children, if they were drawn until now
            if key.level > 1 {
                for child in key.children() {
                    if self.nodes.get(&child).is_some_and(|n| n.patch.is_some()) {
                        self.push(child, wanted, out);
                    }
                }
            }
            return false;
        }
        let mark = out.len();
        let mut whole = true;
        for child in key.children() {
            whole &= self.select(child, wanted, water, now, out);
        }
        if whole || near_real {
            return true;
        }
        // until its children are all there it stands for them
        if self.want(key, rank, now) {
            out.truncate(mark);
            self.push(key, wanted, out);
            return true;
        }
        false
    }

    /// A patch is wanted: whether it is there. Its picture is asked the first time.
    fn want(&mut self, key: Key, rank: f32, now: Instant) -> bool {
        let generation = self.generation();
        let node = self.nodes.entry(key).or_insert_with(|| Node {
            patch: None,
            looked: 0,
            made_from: None,
            building: false,
            pixels: None,
            asked: false,
            missing: None,
            used: now,
        });
        node.used = now;
        if node.missing.is_some_and(|t| now.duration_since(t) > RETRY) {
            node.missing = None;
            node.asked = false;
        }
        let stale = node.patch.is_none() || node.looked != generation;
        if stale
            && node.patch.is_none()
            && !node.asked
            && let Some(tiles) = &mut self.tiles
        {
            node.asked = true;
            tiles.want(key, rank);
        }
        node.patch.is_some()
    }

    fn push(&self, key: Key, wanted: &Chosen, out: &mut Vec<FarDraw>) {
        let Some(patch) = self.nodes.get(&key).and_then(|n| n.patch.clone()) else {
            return;
        };
        let real = if key.level == 1 {
            self.land.get(&(key.x, key.y)).copied()
        } else {
            None
        };
        let origin = key.corner(wanted.origin);
        // all of it real terrain: only the blocks past the objects are left
        if real == Some([u32::MAX; 2]) {
            if patch.blocks.is_empty() {
                return;
            }
            let far = Vec3::new(
                (origin[0] - wanted.eye.x).abs().max((origin[0] + 256.0 - wanted.eye.x).abs()),
                (origin[1] - wanted.eye.y).abs().max((origin[1] + 256.0 - wanted.eye.y).abs()),
                (wanted.eye.z - patch.range[0]).abs().max((wanted.eye.z - patch.range[1]).abs()),
            );
            if far.length() + MOVE < wanted.objects {
                return;
            }
        }
        out.push(FarDraw {
            patch,
            origin,
            size: key.size(),
            real,
        });
    }

    /// Make the patches that can be, a few at a time.
    fn make(&mut self, water: f32) {
        let generation = self.generation();
        // the patches of the last choice only, those not drawn yet first
        let mut ready: Vec<(bool, Key)> = self
            .nodes
            .iter()
            .filter(|(_, n)| !n.building && Some(n.used) == self.last_choice)
            .filter(|(_, n)| match n.patch {
                None => (n.pixels.is_some() || n.missing.is_some()) && (n.made_from.is_none() || n.looked != generation),
                Some(_) => n.looked != generation,
            })
            .map(|(key, n)| (n.patch.is_some(), *key))
            .collect();
        ready.sort_unstable_by_key(|(drawn, _)| *drawn);
        // (from another place each frame: one that waits for something does
        // not hold the others back)
        self.turn = self.turn.wrapping_add(TRIES);
        let late = ready.partition_point(|(drawn, _)| !drawn);
        let (first, others) = ready.split_at_mut(late);
        for part in [first, others] {
            if !part.is_empty() {
                let by = self.turn % part.len();
                part.rotate_left(by);
            }
        }
        for (_, key) in ready.into_iter().take(TRIES) {
            if self.jobs >= JOBS {
                break;
            }
            let Some((cells, mark)) = self.around(key) else {
                continue;
            };
            let Some(node) = self.nodes.get_mut(&key) else { continue };
            if node.made_from == Some(mark) {
                // none of its regions changed
                node.looked = generation;
                continue;
            }
            if node.patch.is_some() && node.pixels.is_none() && node.missing.is_none() {
                // its picture again, from the disk
                if !node.asked
                    && let Some(tiles) = &mut self.tiles
                {
                    node.asked = true;
                    tiles.want(key, 0.0);
                }
                continue;
            }
            node.looked = generation;
            node.building = true;
            let job = Job {
                id: self.next_id,
                key,
                cells,
                pixels: node.pixels.clone(),
                water,
            };
            self.next_id += 1;
            self.jobs += 1;
            let (tx, epoch) = (self.tx.clone(), self.epoch);
            rayon::spawn(move || {
                let _ = tx.send((epoch, key, mark, job.run()));
            });
        }
    }

    /// What is known of a patch's regions and those around it, with a mark of
    /// it all; None while some are still read.
    fn around(&mut self, key: Key) -> Option<(Vec<Known>, u64)> {
        let side = i64::from(key.side());
        let mut out = Vec::with_capacity(((side + 2) * (side + 2)) as usize);
        let mut mark = u64::from(self.water.to_bits());
        let mut whole = true;
        for y in -1..=side {
            for x in -1..=side {
                let cell = u32::try_from(i64::from(key.x) + x)
                    .ok()
                    .zip(u32::try_from(i64::from(key.y) + y).ok())
                    .filter(|c| self.cells.contains(c));
                let known = match cell {
                    None => Known::default(),
                    Some(cell) => match self.store.get(cell) {
                        Some(heights) => {
                            let inside = (0..side).contains(&x) && (0..side).contains(&y);
                            let survey = if inside && key.level <= build::SURVEYED {
                                self.surveys.get(cell)
                            } else {
                                Some(None)
                            };
                            let Some(survey) = survey else {
                                whole = false;
                                continue;
                            };
                            let objects = if inside && self.with_objects && key.level <= build::BLOCKED {
                                self.objects.get(cell)
                            } else {
                                Some(None)
                            };
                            let Some(objects) = objects else {
                                whole = false;
                                continue;
                            };
                            Known {
                                region: true,
                                heights,
                                survey,
                                objects: objects.is_some(),
                            }
                        }
                        None => {
                            whole = false;
                            continue;
                        }
                    },
                };
                let one = match &known.heights {
                    Some(h) => Arc::as_ptr(h) as u64 | 1,
                    None => u64::from(known.region) * 2,
                };
                let seen = known.survey.as_ref().map_or(0, |s| Arc::as_ptr(s) as u64);
                // (only whether there are any)
                let seen = seen ^ u64::from(known.objects);
                mark = (mark.rotate_left(5).wrapping_mul(0x100_0000_01b3) ^ one).rotate_left(9) ^ seen;
                out.push(known);
            }
        }
        whole.then_some((out, mark))
    }

    fn let_go(&mut self, now: Instant) {
        if self.nodes.len() > 2 * aurora_render::far_terrain::MAX_PATCHES as usize {
            self.nodes.retain(|_, n| n.building || now.duration_since(n.used) < UNUSED);
        }
    }

    /// Where it stands, every 10 s under `AURORA_PROFILE`.
    fn log(&mut self, now: Instant) {
        static PROFILED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let profiled = *PROFILED.get_or_init(|| std::env::var_os("AURORA_PROFILE").is_some());
        if !profiled || self.logged.is_some_and(|t| now.duration_since(t).as_secs() < 10) {
            return;
        }
        self.logged = Some(now);
        let kept: usize = self
            .nodes
            .values()
            .filter_map(|n| n.patch.as_ref())
            .map(|p| p.heights.len() * 4 + p.picture.iter().map(|(_, _, d)| d.len()).sum::<usize>())
            .sum();
        log::info!(
            "far terrain: {} regions known, {} patches drawn of {} ({:.1} MB here), {} waiting for their picture, {} regions seen from above, {} with their objects ({} drawn), choice {:.2} ms at most",
            self.cells.len(),
            self.draws.len(),
            self.nodes.len(),
            kept as f64 / 1e6,
            self.nodes.values().filter(|n| n.patch.is_none() && n.missing.is_none()).count(),
            self.surveys.known(),
            self.objects.known(),
            self.models.len(),
            std::mem::take(&mut self.longest).as_secs_f64() * 1e3,
        );
    }
}

/// The one thread that makes what is kept of the regions, one thing at a
/// time: not the frames' pool, which a slow machine has no room in.
#[derive(Default)]
struct Worker {
    jobs: Option<crossbeam_channel::Sender<Box<dyn FnOnce() + Send>>>,
}

impl Worker {
    /// Whether it will be done.
    fn run(&mut self, job: impl FnOnce() + Send + 'static) -> bool {
        if self.jobs.is_none() {
            let (tx, rx) = crossbeam_channel::unbounded::<Box<dyn FnOnce() + Send>>();
            let spawned = std::thread::Builder::new().name("aurora-far-objects".into()).spawn(move || {
                while let Ok(job) = rx.recv() {
                    job();
                }
            });
            if let Err(e) = spawned {
                log::warn!("far objects: cannot start their thread: {e}");
                return false;
            }
            self.jobs = Some(tx);
        }
        let sent = self.jobs.as_ref().is_some_and(|jobs| jobs.send(Box::new(job)).is_ok());
        if !sent {
            // (its thread is gone: another the next time)
            self.jobs = None;
        }
        sent
    }
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The 8 x 8 chunks of real terrain of each 256 m square, from a region's
/// place and its chunks' numbers (`Heightmap::apply_patch`).
pub fn chunk_masks(corner: Cell, across: u32, chunks: impl Iterator<Item = u32>, out: &mut HashMap<Cell, [u32; 2]>) {
    for chunk in chunks {
        let (x, y) = (chunk % across, chunk / across);
        let mask = out.entry((corner.0 + x / CHUNKS, corner.1 + y / CHUNKS)).or_default();
        let bit = y % CHUNKS * CHUNKS + x % CHUNKS;
        mask[(bit / 32) as usize] |= 1 << (bit % 32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_render::far_terrain::PICTURE;

    #[test]
    fn on_opensim_the_land_is_kept_once_the_region_has_said_its_grid() {
        let said = |features, named, named_before| {
            Some(GridSaid {
                features,
                named,
                named_before,
            })
        };
        // Second Life: always
        assert!(grid_sure(None));
        // before the region's features: never
        assert!(!grid_sure(said(false, false, false)));
        assert!(!grid_sure(said(false, false, true)));
        // a grid that names itself
        assert!(grid_sure(said(true, true, true)));
        // a login grid that never names itself
        assert!(grid_sure(said(true, false, false)));
        // a Hypergrid visit to a grid that names none, after one that did
        assert!(!grid_sure(said(true, false, true)));
    }

    #[test]
    fn the_variable_sets_the_distance_or_turns_it_off() {
        assert_eq!(forced_km("8"), Some(8.0));
        assert_eq!(forced_km(" 0 "), Some(0.0));
        assert_eq!(forced_km("-3"), Some(0.0));
        assert_eq!(forced_km("500"), Some(*crate::settings::FAR_TERRAIN_KM.end()));
        assert_eq!(forced_km("0.1"), Some(*crate::settings::FAR_TERRAIN_KM.start()));
        assert_eq!(forced_km("far"), None);
        assert_eq!(forced_km("NaN"), None);
    }

    #[test]
    fn the_crossfade_is_past_the_draw_distance() {
        for dd in [32.0, 64.0, 128.0, 256.0, 1024.0] {
            let (start, band) = seam(dd);
            assert!(band > 0.0 && start >= dd, "{dd}: {start} {band}");
        }
    }

    #[test]
    fn a_curved_planet_hides_what_is_past_its_horizon() {
        assert_eq!(reach(16_000.0, 30.0, 20.0, None), 16_000.0);
        // the Earth's is past the slider's end, a small planet's is not
        assert_eq!(reach(16_000.0, 30.0, 20.0, Some(6_371_000.0)), 16_000.0);
        let small = reach(16_000.0, 30.0, 20.0, Some(1_000_000.0));
        assert!((small - (4472.1 + 8944.3)).abs() < 1.0, "{small}");
        assert!(reach(16_000.0, 20.0, 20.0, Some(1_000_000.0)) < small);
    }

    #[test]
    fn chunks_are_marked_in_their_256_m_square() {
        let mut out = HashMap::new();
        chunk_masks((1000, 1000), 8, [0, 33, 63].into_iter(), &mut out);
        assert_eq!(out[&(1000, 1000)], [1, 1 << 1 | 1 << 31]);
        // a 512 m region's chunks go to its four squares
        let mut out = HashMap::new();
        chunk_masks((1000, 1000), 16, [0, 8, 8 * 16, 8 * 16 + 8].into_iter(), &mut out);
        for cell in [(1000, 1000), (1001, 1000), (1000, 1001), (1001, 1001)] {
            assert_eq!(out[&cell], [1, 0], "{cell:?}");
        }
    }

    /// Answers every picture at the next poll.
    #[derive(Default)]
    struct Sand(Vec<Key>);

    impl TileSource for Sand {
        fn want(&mut self, key: Key, _rank: f32) {
            self.0.push(key);
        }
        fn poll(&mut self) -> Vec<tiles::Answer> {
            let rgba = [196u8, 180, 140, 255].repeat((PICTURE * PICTURE) as usize);
            let picture = Pixels::new(rgba).map(Arc::new);
            self.0.drain(..).map(|k| (k, picture.clone())).collect()
        }
        fn forget(&mut self, gone: &dyn Fn(Key) -> bool) -> Vec<Key> {
            let out = self.0.iter().copied().filter(|k| gone(*k)).collect();
            self.0.retain(|k| !gone(*k));
            out
        }
    }

    const ORIGIN: (u32, u32) = (256_000, 256_000);

    fn far_with(cells: impl Iterator<Item = Cell>) -> FarTerrain {
        let mut far = FarTerrain::new(None);
        far.set_tiles(Box::new(Sand::default()));
        for cell in cells {
            far.cells.insert(cell);
            for level in 1..=tree::LEVELS {
                far.with_land.insert(Key::around(cell, level));
            }
        }
        far
    }

    /// Frames until nothing changes any more.
    fn settle(far: &mut FarTerrain, land: &HashMap<Cell, [u32; 2]>, eye: Vec3, reach: f32, draw_distance: f32) {
        far.set_land(land.len() as u64, land.clone());
        // (by the clock: a busy PC is slow to make the patches)
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline {
            let wanted = Chosen {
                eye,
                origin: ORIGIN,
                reach,
                objects: draw_distance,
                real: far.real_mark,
                map: 0,
            };
            far.choose(&wanted, 20.0, Instant::now());
            far.make(20.0);
            let changed = far.take_made() | far.take_tiles();
            if !changed && far.jobs == 0 && far.nodes.values().all(|n| n.patch.is_some() || Some(n.used) != far.last_choice) {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// How many times the drawn patches cover each region within `reach`.
    fn cover(far: &FarTerrain) -> HashMap<Cell, u32> {
        let mut out = HashMap::new();
        for d in far.draws.iter() {
            let n = (d.size / 256.0) as i64;
            let x0 = (i64::from(ORIGIN.0) + d.origin[0] as i64) / 256;
            let y0 = (i64::from(ORIGIN.1) + d.origin[1] as i64) / 256;
            for y in 0..n {
                for x in 0..n {
                    *out.entry(((x0 + x) as u32, (y0 + y) as u32)).or_default() += 1;
                }
            }
        }
        out
    }

    #[test]
    fn every_region_in_reach_is_covered_once() {
        let all = (980..1020).flat_map(|y| (980..1020).map(move |x| (x, y)));
        let mut far = far_with(all);
        let eye = Vec3::new(128.0, 128.0, 60.0);
        settle(&mut far, &HashMap::new(), eye, 3000.0, 64.0);
        let cover = cover(&far);
        assert!(cover.values().all(|&n| n == 1), "a region drawn twice");
        for y in 990..1010 {
            for x in 990..1010 {
                let key = Key { level: 1, x, y };
                if key.distance(ORIGIN, eye, 20.0) < 2900.0 {
                    assert_eq!(cover.get(&(x, y)), Some(&1), "{x},{y}");
                }
            }
        }
    }

    #[test]
    fn real_land_is_marked_and_never_merged() {
        let all = (990..1010).flat_map(|y| (990..1010).map(move |x| (x, y)));
        let mut far = far_with(all);
        // real land under the camera, and far away (a neighbour kept loaded)
        let land = HashMap::from([((1000, 1000), [u32::MAX; 2]), ((1008, 1000), [0xff, 0])]);
        settle(&mut far, &land, Vec3::new(128.0, 128.0, 60.0), 4000.0, 512.0);
        let at = |cell: Cell| {
            far.draws
                .iter()
                .find(|d| {
                    let x = (cell.0 * 256) as f32 - ORIGIN.0 as f32 + 128.0 - d.origin[0];
                    let y = (cell.1 * 256) as f32 - ORIGIN.1 as f32 + 128.0 - d.origin[1];
                    x > 0.0 && x < d.size && y > 0.0 && y < d.size
                })
                .cloned()
        };
        assert!(at((1000, 1000)).is_none(), "all of it is real terrain");
        let kept = at((1008, 1000)).expect("drawn past its real chunks");
        assert_eq!((kept.size, kept.real), (256.0, Some([0xff, 0])));
        assert_eq!(at((1005, 1000)).expect("no real land").real, None);
    }

    #[test]
    fn real_land_is_not_drawn_over_however_far() {
        let mut far = far_with([(1000, 1000), (1001, 1000)].into_iter());
        // 400 m up at a draw distance of 64 m: all of it is far past that
        let eye = Vec3::new(256.0, 128.0, 400.0);
        let whole = HashMap::from([((1000, 1000), [u32::MAX; 2])]);
        settle(&mut far, &whole, eye, 2000.0, 64.0);
        let drawn: Vec<_> = far.draws.iter().map(|d| d.origin).collect();
        assert_eq!(drawn, [[256.0, 0.0]], "the region that has not come alone");
        let real = RealLand {
            origin: [0.0, 0.0],
            real: [u32::MAX; 2],
        };
        assert_eq!(*far.real_land, [real], "pointed at as real land");
        // both have come, the second but for one chunk: its patch is there for it
        let most = [u32::MAX - 1, u32::MAX];
        let both = HashMap::from([((1000, 1000), [u32::MAX; 2]), ((1001, 1000), most)]);
        settle(&mut far, &both, eye, 2000.0, 64.0);
        let drawn: Vec<_> = far.draws.iter().map(|d| (d.origin, d.real)).collect();
        assert_eq!(drawn, [([256.0, 0.0], Some(most))]);
        assert_eq!(far.real_land.len(), 2);
    }

    #[test]
    fn a_frame_without_patches_still_carries_the_surveys_and_the_objects() {
        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.main_region = Some(aurora_net::origin_to_handle(ORIGIN.0, ORIGIN.1));
        let mut far = far_with(std::iter::empty());
        far.set_land(1, HashMap::from([((1000, 1000), [u32::MAX; 2])]));
        let input = Input {
            eye: Vec3::new(128.0, 128.0, 400.0),
            distance: 2000.0,
            draw_distance: 64.0,
            radius: None,
            grid: None,
            keep: false,
            objects: false,
            limits: objects::Limits::HIGH,
            dt: 0.016,
            objects_lead: 0.0,
            survey: false,
            quiet: true,
        };
        let frame = far.update(&mut world, &input).expect("a frame");
        assert!(frame.draws.is_empty());
        assert_eq!(frame.land.len(), 1);
    }

    #[test]
    fn the_map_is_asked_once_arrived_the_nearest_block_first() {
        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.main_region = Some(aurora_net::origin_to_handle(ORIGIN.0, ORIGIN.1));
        let mut far = far_with(std::iter::empty());
        let input = Input {
            eye: Vec3::new(128.0, 128.0, 60.0),
            distance: 8000.0,
            draw_distance: 64.0,
            radius: None,
            grid: None,
            keep: false,
            objects: false,
            limits: objects::Limits::HIGH,
            dt: 0.016,
            objects_lead: 0.0,
            survey: false,
            quiet: true,
        };
        let asked = |world: &mut World| -> Vec<(u16, u16)> {
            let commands = world.map.take_commands();
            commands
                .into_iter()
                .filter_map(|c| match c {
                    aurora_net::NetCommand::MapBlockRequest { min_x, min_y, .. } => Some((min_x, min_y)),
                    _ => None,
                })
                .collect()
        };
        assert!(!world.movement_complete);
        assert!(far.update(&mut world, &input).is_some(), "the rest goes on");
        assert!(asked(&mut world).is_empty());
        world.movement_complete = true;
        far.update(&mut world, &input);
        assert_eq!(asked(&mut world), [(992, 992), (992, 996), (992, 1000), (992, 1004)]);
    }

    #[test]
    fn a_region_seen_later_takes_its_heights() {
        let mut far = far_with([(1000, 1000), (1003, 1000)].into_iter());
        let eye = Vec3::new(128.0, 128.0, 60.0);
        settle(&mut far, &HashMap::new(), eye, 2000.0, 64.0);
        let highest = |far: &FarTerrain| far.draws.iter().map(|d| d.patch.range[1]).fold(0.0, f32::max);
        assert!((highest(&far) - 22.5).abs() < 0.1, "flat land until then");
        let hills = RegionHeights::new(&[95.0; heights::SAMPLES * heights::SAMPLES], 20.0, 0).expect("heights");
        far.put_heights((1003, 1000), hills);
        for _ in 0..50 {
            settle(&mut far, &HashMap::new(), eye, 2000.0, 64.0);
            if highest(&far) > 90.0 {
                return;
            }
        }
        panic!("{}", highest(&far));
    }
}
