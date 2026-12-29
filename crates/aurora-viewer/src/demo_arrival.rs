//! AURORA_DEMO_ARRIVAL=<folder>[,net=<ms>][,bw=<Mb/s>][,n=<objects>][,turn=<s>][,avatars=<n>][,worn=<m>][,own=<n>][,away=<from>-<to>][,pbr=1][,meshfail=<s>][,run=<number>]:
//! an arrival in a busy region, to measure what the loading shows first.
//! With `meshfail`, the server refuses mesh requests (403) for that many
//! seconds, to see the meshes come back after their downloads failed.
//!
//! `n` objects (1,200 by default) arrive all around our avatar, the nearest
//! first and about 600 a second as a simulator sends them, from 3 to 120 m
//! away and larger with the distance; one in three is a mesh, each has its
//! own texture. `avatars` avatars (16 by default) stand nearby, each playing
//! two animations and, with `worn`, wearing that many rigged meshes (the
//! `.mesh` files of the folder that have a skin), each with its texture.
//! With `pbr=1`, one object in twelve, a prim, wears a PBR material (the `.mat` files of
//! its `mat` subfolder); the textures they name are served from the `tex`
//! subfolder when it holds them, else another one in their place. The default
//! textures of the sky and the water are served from `tex` too, but never
//! replaced: a 404 when it does not hold them.
//! Every asset is downloaded from the local asset server
//! (demo_asset_server.rs, on this machine only), which answers each request
//! after `net` milliseconds (200 by default), the bodies sharing `bw`
//! megabits a second when given (a link held by its throughput): the textures (`.j2c`), meshes
//! (`.mesh`, static ones) and animations (`.anim`) are the files of
//! `<folder>`'s `tex`, `mesh` and `anim` subfolders, under ids proper to the
//! run, so no disk cache holds them. With `run`, the ids are those of that
//! number: a later launch given the same one finds in the demo's disk cache
//! what the earlier one downloaded and made (the generated levels of
//! detail of the meshes among them), as a place seen again. `turn` seconds after the first objects
//! (3 by default) the avatar turns round: what was behind is now in front.
//! With `own`, our avatar wears that many rigged meshes, and the log tells
//! once a second how they are drawn. With `away`, the camera leaves it for the
//! others between these two seconds, then comes back.
//!
//! The log tells when half, nine tenths and all of what is in front of the
//! camera after the turn showed (its geometry built and its texture with its
//! first pixels), weighted by size on screen (`demo arrival: front`; not with
//! `away`, that leads the camera),
//! the same for everything around (`demo arrival: all`), when the
//! animations arrived (`demo arrival: animations`), when what the avatars
//! wear showed (`demo arrival: worn`, with `worn`), then what the server
//! sent (`demo arrival: done`).

use super::{HANDLE, height, prim, shape, te};
use crate::scene::{GeomKey, Scene};
use crate::world::World;
use crate::world::eep;
use aurora_net::NetEvent;
use aurora_prim::ExtraParams;
use aurora_prim::params::*;
use glam::{Quat, Vec2, Vec3};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Objects sent every `WAVE_EVERY`: about what a simulator sends on an
/// arrival when it is asked for 4,000 kb/s (network audit, item 11).
const WAVE: usize = 150;
const WAVE_EVERY: Duration = Duration::from_millis(250);
/// The arrival starts once the loading fade is over.
const FIRST_FRAME: u64 = 300;
const FIRST_AFTER: Duration = Duration::from_secs(4);
const AVATARS: u32 = 16;
const ANIMS_EACH: u32 = 2;
/// Distinct meshes, cycled over the mesh objects, and rigged ones over
/// what the avatars wear.
const MESHES: usize = 400;
const RIGGED: usize = 300;
/// The most objects that `n=` gives.
const MOST_OBJECTS: u32 = 20_000;
/// Local ids of the objects, of the avatars and of what they wear: each
/// range starts after the end of the one before.
const FIRST_LOCAL_ID: u32 = 120_000;
const FIRST_AVATAR_ID: u32 = 200_000;
const FIRST_WORN_ID: u32 = 210_000;
const _: () = assert!(FIRST_LOCAL_ID + MOST_OBJECTS <= FIRST_AVATAR_ID);
/// `away=`: how far the others stand from our avatar, in metres.
const AWAY: f32 = 60.0;
/// ... and how long the camera takes to go there, and to come back.
const FLIGHT: f32 = 1.5;
/// Half the angle of what counts as in front after the turn.
const FRONT_COS: f32 = 0.707;
/// Shares the log tells, in tenths.
const STEPS: [u32; 3] = [5, 9, 10];

const IDS: u128 = 0xDEA2_21A0_0000_0000_0000_0000_0000_0000;
const KIND_TEXTURE: u32 = 1;
const KIND_MESH: u32 = 2;
const KIND_ANIM: u32 = 3;
const KIND_AVATAR: u32 = 4;
const KIND_RIGGED: u32 = 5;
const KIND_MATERIAL: u32 = 6;
/// Distinct PBR materials, cycled.
const MATERIALS: usize = 300;

/// Part of the ids proper to this run: never in a disk cache, unless the
/// `run` option names an earlier one.
static RUN: AtomicU32 = AtomicU32::new(0);

fn id(kind: u32, i: u32) -> Uuid {
    Uuid::from_u128(IDS | (RUN.load(Ordering::Relaxed) as u128) << 32 | (kind as u128) << 24 | (i & 0xFF_FFFF) as u128)
}

/// Kind and number of one of the run's ids.
fn parse_id(id: &Uuid) -> Option<(u32, u32)> {
    let n = id.as_u128();
    let run = IDS | (RUN.load(Ordering::Relaxed) as u128) << 32;
    (n & !(u32::MAX as u128) == run).then_some(((n >> 24) as u32 & 0xFF, n as u32 & 0xFF_FFFF))
}

/// The default textures of the sky and the water: asked for by the same route
/// as the textures a material names.
const ENVIRONMENT: [Uuid; 6] = [
    eep::DEFAULT_CLOUD_ID,
    eep::DEFAULT_MOON_ID,
    eep::DEFAULT_WATER_NORMAL,
    eep::DEFAULT_RAINBOW_ID,
    eep::DEFAULT_HALO_ID,
    eep::DEFAULT_BLOOM_ID,
];

/// The file served for a texture `id` that is not one of the run's: `own`,
/// its file in the folder, when there is one, else one of `others`, chosen by
/// its id, for a texture a material names. The sky's and the water's defaults
/// get no other file: the disk cache every demo shares would keep it under
/// their id (striped water in all the later demos), while a 404 leaves the
/// demo its built-in waves, clouds and moon.
fn named_texture(id: &Uuid, own: Option<PathBuf>, others: &[PathBuf]) -> Option<PathBuf> {
    if own.is_some() || ENVIRONMENT.contains(id) {
        return own;
    }
    let i = id.as_u128().checked_rem(others.len() as u128)?;
    others.get(i as usize).cloned()
}

/// The files the server hands out.
struct Files {
    textures: Vec<PathBuf>,
    meshes: Vec<PathBuf>,
    rigged: Vec<PathBuf>,
    anims: Vec<PathBuf>,
    materials: Vec<PathBuf>,
    /// The folder's `tex`: the textures a material names and the defaults of
    /// the sky and the water, by their id.
    tex_dir: PathBuf,
}

/// Files of `dir` with extension `ext` and a size within `bytes`, in name
/// order, at most `most` of them that `keep` accepts.
fn list_files(dir: &Path, ext: &str, bytes: std::ops::Range<u64>, most: usize, keep: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| log::warn!("demo arrival: {}: {e}", dir.display()))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == ext))
        .collect();
    all.sort();
    all.into_iter()
        .filter(|p| std::fs::metadata(p).is_ok_and(|m| bytes.contains(&m.len())))
        .filter(|p| super::source::usable(p) && keep(p))
        .take(most)
        .collect()
}

/// A mesh whose header reads, rigged (with a skin) or not.
fn mesh_with_skin(path: &Path, skin: bool) -> bool {
    super::source::read(path)
        .ok()
        .and_then(|d| aurora_assets::parse_mesh_header(&d).ok())
        .is_some_and(|h| h.skin.is_some() == skin && h.lods.iter().any(Option::is_some))
}

struct Placed {
    pos: Vec3,
    size: f32,
    texture: Uuid,
    mesh: Option<Uuid>,
    /// Its PBR material (`pbr=1`).
    material: Option<Uuid>,
    /// Its object's id (`prim`'s).
    full_id: Uuid,
}

/// Requests the server answered, per kind.
#[derive(Default)]
struct Served {
    requests: [AtomicU32; 4],
}

struct Run {
    objects: Vec<Placed>,
    order: Vec<usize>,
    anims: Vec<Uuid>,
    sent: usize,
    started: Instant,
    last_wave: Option<Instant>,
    start: Vec3,
    front: Vec2,
    turned: bool,
    /// What the avatars wear: object and texture ids.
    worn: Vec<(Uuid, Uuid)>,
    /// `own=`: what ours wears, and the second last told.
    own: Vec<Uuid>,
    told_own: u32,
    told: [usize; 4],
    done: bool,
    served: Arc<Served>,
    link: Arc<super::asset_server::Link>,
}

pub struct ArrivalDemo {
    delay: Duration,
    /// `bw=`: the link's bandwidth in megabits a second.
    mbps: Option<f64>,
    n: u32,
    turn: Duration,
    /// `avatars=`, and `worn=` rigged meshes each.
    avatars: u32,
    worn: u32,
    /// `own=`: rigged meshes our avatar wears.
    own: u32,
    /// `away=<from>-<to>`: seconds between which the camera is far from it.
    away: Option<(f32, f32)>,
    /// `pbr=1`: PBR materials on one object in twelve.
    pbr: bool,
    /// `meshfail=`: seconds during which the server refuses mesh requests.
    mesh_outage: Option<Duration>,
    files: Arc<OnceLock<Files>>,
    armed: Option<Instant>,
    run: Option<Run>,
}

fn option<T: std::str::FromStr>(value: &str, name: &str) -> Option<T> {
    value
        .split(',')
        .find_map(|p| p.trim().strip_prefix(name)?.strip_prefix('=')?.trim().parse().ok())
}

/// Whether what is drawn has less detail than what is asked for: a coarser
/// level, or a lighter version of the high one.
fn below(wanted: Option<GeomKey>, drawn: Option<GeomKey>) -> bool {
    wanted.and_then(GeomKey::detail) > drawn.and_then(GeomKey::detail)
}

/// The `w`th thing worn: a rigged mesh of the folder with its texture, on
/// the avatar `wearer`.
fn rigged_mesh(wearer: u32, w: u32, objects: u32) -> super::ObjectUpdate {
    let mesh = SculptParams {
        texture: id(KIND_RIGGED, w),
        sculpt_type: LL_SCULPT_TYPE_MESH,
    };
    let mut t = (*te([1.0; 4], 0, false, 0.0)).clone();
    for f in &mut t.faces {
        f.texture = id(KIND_TEXTURE, objects + w);
    }
    let mut o = prim(
        FIRST_WORN_ID + w,
        Vec3::ZERO,
        Quat::IDENTITY,
        Vec3::splat(1.0),
        aurora_prim::VolumeParams {
            sculpt: Some(mesh),
            ..Default::default()
        },
        Arc::new(t),
        ExtraParams {
            sculpt: Some(mesh),
            ..Default::default()
        },
        "",
    );
    o.parent_id = wearer;
    o.state = 0x10; // chest (a rigged mesh follows the skeleton)
    o
}

impl ArrivalDemo {
    /// With `away=`, the camera: three metres from our avatar, but among
    /// the others for a while, turning round.
    pub fn view(&self, world: &World) -> Option<(Vec3, Vec3)> {
        let (from, to) = self.away?;
        let at = self.run.as_ref()?.started.elapsed().as_secs_f32();
        let me = world.objects.get(world.objects.index_of_uuid(&world.agent_id)?)?;
        let ours = me.position + Vec3::Z * 0.4;
        let near = ours + Vec3::new(-3.0, 0.0, 0.3);
        let far = ours + Vec3::X * AWAY;
        let round = far + Vec3::new((at * 0.6).cos(), (at * 0.6).sin(), 0.0);
        let share = ((at - from).min(to - at) / FLIGHT).clamp(0.0, 1.0);
        let share = share * share * (3.0 - 2.0 * share);
        Some((near.lerp(far, share), ours.lerp(round, share)))
    }

    /// With `own=`, once a second: what our outfit is drawn with.
    fn tell_own(run: &mut Run, scene: &Scene, world: &World) {
        let second = run.started.elapsed().as_secs() as u32;
        if run.own.is_empty() || std::mem::replace(&mut run.told_own, second) == second {
            return;
        }
        let (mut levels, mut asked, mut lower) = ([0; 5], 0, 0);
        for id in &run.own {
            let g = world.objects.index_of_uuid(id).and_then(|i| scene.gpu.get(i));
            let drawn = g.and_then(|g| g.geom).and_then(|k| k.level());
            let wants = g.and_then(|g| g.wanted_geom).and_then(|k| k.level());
            levels[drawn.map_or(4, usize::from)] += 1;
            asked += usize::from(wants == Some(3));
            lower += usize::from(g.is_some_and(|g| below(g.wanted_geom, g.geom)));
        }
        let others = scene
            .gpu
            .iter()
            .filter(|g| g.rigged && matches!(g.wanted_geom, Some(GeomKey::Mesh { .. })));
        let short = others.filter(|g| below(g.wanted_geom, g.geom)).count();
        log::info!("demo arrival: {short} worn meshes in all below their level at {second} s");
        log::info!(
            "demo arrival: our outfit at {second} s: lowest {} low {} medium {} high {} none {}; {asked} ask for the high level, {lower} drawn below what they ask for",
            levels[0],
            levels[1],
            levels[2],
            levels[3],
            levels[4]
        );
    }

    pub fn from_env() -> Option<Self> {
        let value = std::env::var("AURORA_DEMO_ARRIVAL").ok()?;
        let folder = PathBuf::from(value.split(',').next()?.trim());
        let n = option::<u32>(&value, "n").unwrap_or(1200).clamp(10, MOST_OBJECTS);
        let nanos = std::time::UNIX_EPOCH.elapsed().map_or(1, |t| t.subsec_nanos());
        RUN.store(option::<u32>(&value, "run").unwrap_or(nanos).max(1), Ordering::Relaxed);
        // (the files are looked over off the main thread, during the login fade)
        let files = Arc::new(OnceLock::new());
        let ready = files.clone();
        let objects = n as usize;
        let avatars = option::<u32>(&value, "avatars").unwrap_or(AVATARS).clamp(1, 200);
        let worn = option::<u32>(&value, "worn").unwrap_or(0).min(32);
        let own = option::<u32>(&value, "own").unwrap_or(0).min(64);
        let pbr = option::<u32>(&value, "pbr").is_some_and(|p| p > 0);
        let spawned = std::thread::Builder::new().name("demo-arrival-files".into()).spawn(move || {
            let textures = list_files(&folder.join("tex"), "j2c", 4096..8 << 20, objects, |_| true);
            let meshes = list_files(&folder.join("mesh"), "mesh", 4096..512 << 10, MESHES, |p| mesh_with_skin(p, false));
            let rigged = if worn + own > 0 {
                list_files(&folder.join("mesh"), "mesh", 4096..2 << 20, RIGGED, |p| mesh_with_skin(p, true))
            } else {
                Vec::new()
            };
            let materials = if pbr {
                list_files(&folder.join("mat"), "mat", 16..1 << 20, MATERIALS, |_| true)
            } else {
                Vec::new()
            };
            let anims = list_files(
                &folder.join("anim"),
                "anim",
                512..256 << 10,
                (avatars * ANIMS_EACH) as usize,
                |_| true,
            );
            log::info!(
                "demo arrival: {} textures, {} static meshes, {} rigged meshes, {} animations, {} materials to serve",
                textures.len(),
                meshes.len(),
                rigged.len(),
                anims.len(),
                materials.len()
            );
            let _ = ready.set(Files {
                textures,
                meshes,
                rigged,
                anims,
                materials,
                tex_dir: folder.join("tex"),
            });
        });
        if let Err(e) = spawned {
            log::warn!("demo arrival: files not looked over ({e})");
            return None;
        }
        Some(ArrivalDemo {
            delay: Duration::from_millis(option(&value, "net").unwrap_or(200)),
            mbps: option(&value, "bw"),
            n,
            turn: Duration::from_secs_f32(option::<f32>(&value, "turn").unwrap_or(3.0).max(0.0)),
            avatars,
            worn,
            own,
            away: option::<String>(&value, "away").and_then(|v| {
                let (from, to) = v.split_once('-')?;
                Some((from.parse().ok()?, to.parse().ok()?))
            }),
            pbr,
            mesh_outage: option::<f32>(&value, "meshfail").map(|s| Duration::from_secs_f32(s.max(0.0))),
            files,
            armed: None,
            run: None,
        })
    }

    /// Start the server, place the objects and the avatars.
    fn begin(&mut self, world: &mut World) -> Option<Run> {
        let files = self.files.get()?;
        if files.textures.is_empty()
            || files.meshes.is_empty()
            || files.anims.is_empty()
            || (self.worn + self.own > 0 && files.rigged.is_empty())
            || (self.pbr && files.materials.is_empty())
        {
            log::warn!("demo arrival: textures, meshes or animations missing from the folder");
            return None;
        }
        let served = Arc::new(Served::default());
        let resolve: super::asset_server::Resolve = {
            let files = self.files.clone();
            let served = served.clone();
            Arc::new(move |kind, id| {
                let files = files.get()?;
                let Some((k, i)) = parse_id(id) else {
                    // a texture a material names, or one of the sky or the
                    // water
                    if kind != "texture" {
                        return None;
                    }
                    let own = files.tex_dir.join(format!("{id}.j2c"));
                    let path = named_texture(id, super::source::usable(&own).then_some(own), &files.textures)?;
                    served.requests[0].fetch_add(1, Ordering::Relaxed);
                    return Some(path);
                };
                let (list, slot) = match (kind, k) {
                    ("texture", KIND_TEXTURE) => (&files.textures, 0),
                    ("mesh", KIND_MESH) => (&files.meshes, 1),
                    ("mesh", KIND_RIGGED) => (&files.rigged, 1),
                    ("animatn", KIND_ANIM) => (&files.anims, 2),
                    ("material", KIND_MATERIAL) => (&files.materials, 3),
                    _ => return None,
                };
                let path = list.get(i as usize % list.len())?.clone();
                served.requests[slot].fetch_add(1, Ordering::Relaxed);
                Some(path)
            })
        };
        let link = super::asset_server::Link::refusing_meshes(self.delay, self.mbps, self.mesh_outage);
        let url = match super::asset_server::start_assets(resolve, link.clone()) {
            Ok(url) => url,
            Err(e) => {
                log::warn!("demo arrival: no local asset server ({e})");
                return None;
            }
        };
        let mut caps = world.main().map(|r| (*r.caps).clone()).unwrap_or_default();
        caps.insert("ViewerAsset".to_owned(), url);
        world.apply(NetEvent::Capabilities {
            handle: HANDLE,
            caps: Arc::new(caps),
        });
        let start = world.agent.position;
        let yaw = world.agent.yaw + std::f32::consts::PI;
        let n = self.n as usize;
        let objects: Vec<Placed> = (0..n)
            .map(|i| {
                // a disc around the avatar, denser near it (golden angle)
                let u = (i as f32 + 0.5) / n as f32;
                let d = 3.0 + 117.0 * u.powf(1.6);
                let a = i as f32 * 2.399_963;
                let size = 0.6 + d * 0.05 + (i % 4) as f32 * 0.4;
                let (x, y) = ((start.x + a.cos() * d).clamp(2.0, 254.0), (start.y + a.sin() * d).clamp(2.0, 254.0));
                Placed {
                    pos: Vec3::new(x, y, height(x, y) + size * 0.5),
                    size,
                    texture: id(KIND_TEXTURE, i as u32),
                    full_id: Uuid::from_u128(0xA0E0_0000_0000_0000_0000_0000_0000_0000 | (FIRST_LOCAL_ID + i as u32) as u128),
                    mesh: (i % 3 == 0).then(|| id(KIND_MESH, (i / 3) as u32)),
                    // (one object in twelve, a prim)
                    material: (self.pbr && i % 3 == 1 && i % 4 == 1).then(|| id(KIND_MATERIAL, i as u32)),
                }
            })
            .collect();
        // the nearest first, as a simulator's interest list sends them
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by(|&a, &b| {
            let d = |i: usize| objects[i].pos.truncate().distance(start.truncate());
            d(a).total_cmp(&d(b))
        });
        // the avatars and their animations, with the first objects
        let boxp = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
        let mut avatars = Vec::new();
        let mut anims = Vec::new();
        let mut played = Vec::new();
        let mut worn = Vec::new();
        let count = self.avatars;
        for k in 0..count {
            let a = k as f32 * std::f32::consts::TAU / count as f32;
            let d = 5.0 + (k % 4) as f32 * 5.0;
            // (with `away=`, the crowd is where the camera goes)
            let far = if self.away.is_some() { AWAY } else { 0.0 };
            let (x, y) = (start.x + far + a.cos() * d, start.y + a.sin() * d);
            let mut o = prim(
                FIRST_AVATAR_ID + k,
                Vec3::new(x, y, height(x, y) + 0.85),
                Quat::from_rotation_z(a + std::f32::consts::PI),
                Vec3::new(0.45, 0.6, 1.9),
                boxp,
                te([0.2, 0.2, 0.25, 1.0], 0, false, 0.0),
                ExtraParams::default(),
                "",
            );
            o.pcode = LL_PCODE_LEGACY_AVATAR;
            o.full_id = id(KIND_AVATAR, k);
            o.name_values = format!("FirstName STRING RW SV Arrival\nLastName STRING RW SV {k}");
            avatars.push(o);
            // what it wears: rigged meshes, each with its texture
            for j in 0..self.worn {
                let w = k * self.worn + j;
                avatars.push(rigged_mesh(FIRST_AVATAR_ID + k, w, n as u32));
                worn.push((avatars[avatars.len() - 1].full_id, id(KIND_TEXTURE, n as u32 + w)));
            }
            let list: Vec<(Uuid, i32)> = (0..ANIMS_EACH).map(|j| (id(KIND_ANIM, k * ANIMS_EACH + j), j as i32 + 1)).collect();
            anims.extend(list.iter().map(|(a, _)| *a));
            // (standing as the demo's avatars do, under what is downloaded:
            // the files may be partial poses)
            let mut playing = vec![(super::IDLE_ANIM, 0)];
            playing.extend(list);
            played.push(NetEvent::AvatarAnimations {
                sources: Vec::new(),
                avatar: id(KIND_AVATAR, k),
                anims: playing,
            });
        }
        // ours, dressed as one more of them
        let mut own = Vec::new();
        if let Some(me) = world
            .objects
            .index_of_uuid(&world.agent_id)
            .and_then(|i| world.objects.get(i))
            .map(|o| o.key.local_id)
        {
            for j in 0..self.own {
                let o = rigged_mesh(me, count * self.worn + j, n as u32);
                own.push(o.full_id);
                avatars.push(o);
            }
        }
        world.apply(NetEvent::ObjectUpdates {
            handle: HANDLE,
            objects: avatars,
        });
        for ev in played {
            world.apply(ev);
        }
        let meshes = objects.iter().filter(|o| o.mesh.is_some()).count();
        log::info!(
            "demo arrival: {} objects ({} meshes), {} animations on {} avatars wearing {} rigged meshes, {} ms a request, {}, turn after {:.1} s",
            n,
            meshes,
            anims.len(),
            count,
            worn.len(),
            self.delay.as_millis(),
            self.mbps.map_or("no bandwidth limit".to_owned(), |m| format!("{m} Mb/s")),
            self.turn.as_secs_f32()
        );
        Some(Run {
            objects,
            order,
            anims,
            sent: 0,
            started: Instant::now(),
            last_wave: None,
            start,
            front: Vec2::new(yaw.cos(), yaw.sin()),
            turned: false,
            worn,
            own,
            told_own: 0,
            told: [0; 4],
            done: false,
            served,
            link,
        })
    }

    pub fn tick(&mut self, frame: u64, world: &mut World, scene: &Scene) {
        let armed = *self.armed.get_or_insert_with(Instant::now);
        if frame < FIRST_FRAME || armed.elapsed() < FIRST_AFTER {
            return;
        }
        if self.run.is_none() {
            if self.files.get().is_none() {
                return;
            }
            self.run = self.begin(world);
            if self.run.is_none() {
                // (said in the log; not tried again)
                self.armed = Some(Instant::now() + Duration::from_secs(1 << 20));
                return;
            }
        }
        let (turn, led) = (self.turn, self.away.is_some());
        let Some(run) = self.run.as_mut() else {
            return;
        };
        Self::tell_own(run, scene, world);
        if run.done {
            return;
        }
        let now = Instant::now();
        let elapsed = now.duration_since(run.started).as_secs_f32();
        if run.sent < run.order.len() && run.last_wave.is_none_or(|t| now.duration_since(t) >= WAVE_EVERY) {
            run.last_wave = Some(now);
            let end = (run.sent + WAVE).min(run.order.len());
            let objects = run.order[run.sent..end]
                .iter()
                .map(|&i| {
                    let p = &run.objects[i];
                    let mut t = (*te([1.0; 4], 0, false, 0.0)).clone();
                    for f in &mut t.faces {
                        f.texture = p.texture;
                    }
                    let (volume, extra) = match p.mesh {
                        Some(mesh) => {
                            let sculpt = SculptParams {
                                texture: mesh,
                                sculpt_type: LL_SCULPT_TYPE_MESH,
                            };
                            (
                                aurora_prim::VolumeParams {
                                    sculpt: Some(sculpt),
                                    ..Default::default()
                                },
                                ExtraParams {
                                    sculpt: Some(sculpt),
                                    ..Default::default()
                                },
                            )
                        }
                        None => (
                            shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0),
                            ExtraParams {
                                render_materials: p.material.map_or_else(Vec::new, |m| (0..6).map(|f| (f, m)).collect()),
                                ..Default::default()
                            },
                        ),
                    };
                    prim(
                        FIRST_LOCAL_ID + i as u32,
                        p.pos,
                        Quat::IDENTITY,
                        Vec3::splat(p.size),
                        volume,
                        Arc::new(t),
                        extra,
                        "",
                    )
                })
                .collect();
            world.apply(NetEvent::ObjectUpdates { handle: HANDLE, objects });
            run.sent = end;
        }
        if !run.turned && elapsed >= turn.as_secs_f32() {
            run.turned = true;
            world.agent.yaw += std::f32::consts::PI;
            log::info!("demo arrival: turned round after {elapsed:.2} s");
        }
        if !frame.is_multiple_of(10) {
            return;
        }
        // shares shown of what is in front, of everything, of the animations
        let (mut front, mut front_all, mut all, mut all_all) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for p in &run.objects[..] {
            let to = p.pos.truncate() - run.start.truncate();
            let d = to.length().max(1.0);
            let w = p.size / d;
            // (its geometry is built and its texture shows its first pixels;
            // with a PBR material, the material and its base color texture)
            let built = world
                .objects
                .index_of_uuid(&p.full_id)
                .and_then(|i| scene.gpu.get(i))
                .is_some_and(|g| g.geom.is_some());
            let textured = match p.material {
                Some(m) => scene.materials.peek(&m).is_some_and(|m| {
                    // (one nothing asks for: the object is too small on
                    // screen to be drawn)
                    m.base_color_texture.is_none_or(|t| {
                        scene.textures.decoded_level(&t).is_some() || scene.textures.is_unavailable(&t) || !scene.textures.is_wanted(&t)
                    })
                }),
                None => scene.textures.decoded_level(&p.texture).is_some(),
            };
            let shown = built && textured;
            let ahead = to.normalize_or_zero().dot(run.front) > FRONT_COS;
            all_all += w;
            all += if shown { w } else { 0.0 };
            if ahead {
                front_all += w;
                front += if shown { w } else { 0.0 };
            }
        }
        let anims = run.anims.iter().filter(|a| scene.anims.asset_settled(a)).count() as f32;
        // what the avatars wear, built and with its texture (all of it when
        // they wear nothing)
        let dressed = run
            .worn
            .iter()
            .filter(|(object, texture)| {
                let built = world
                    .objects
                    .index_of_uuid(object)
                    .and_then(|i| scene.gpu.get(i))
                    .is_some_and(|g| g.geom.is_some());
                built && scene.textures.decoded_level(texture).is_some()
            })
            .count();
        let shares = [
            ("front", front / front_all.max(1e-6)),
            ("all", all / all_all.max(1e-6)),
            ("animations", anims / run.anims.len().max(1) as f32),
            (
                "worn",
                if run.worn.is_empty() {
                    1.0
                } else {
                    dressed as f32 / run.worn.len() as f32
                },
            ),
        ];
        for (k, (name, share)) in shares.iter().enumerate() {
            // (nothing to tell: nobody is dressed, or the camera is led
            // elsewhere)
            if (*name == "worn" && run.worn.is_empty()) || (*name == "front" && led) {
                run.told[k] = STEPS.len();
                continue;
            }
            while run.told[k] < STEPS.len() && *share * 10.0 >= STEPS[run.told[k]] as f32 - 1e-4 {
                log::info!("demo arrival: {name} {}0% shown after {elapsed:.2} s", STEPS[run.told[k]]);
                run.told[k] += 1;
            }
        }
        if run.told.iter().all(|t| *t == STEPS.len()) && run.sent == run.order.len() {
            run.done = true;
            let s = &run.served;
            let mb = |kind: &str| run.link.sent(kind) as f32 / 1e6;
            log::info!(
                "demo arrival: done after {elapsed:.2} s; served {} texture requests ({:.1} MB), {} mesh requests ({:.1} MB), {} animation requests ({:.2} MB), {} material requests ({:.2} MB)",
                s.requests[0].load(Ordering::Relaxed),
                mb("texture"),
                s.requests[1].load(Ordering::Relaxed),
                mb("mesh"),
                s.requests[2].load(Ordering::Relaxed),
                mb("animatn"),
                s.requests[3].load(Ordering::Relaxed),
                mb("material"),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_tell_their_kind_and_number() {
        RUN.store(77, Ordering::Relaxed);
        assert_eq!(parse_id(&id(KIND_MESH, 41)), Some((KIND_MESH, 41)));
        assert_eq!(parse_id(&id(KIND_TEXTURE, 0xFF_FFFF)), Some((KIND_TEXTURE, 0xFF_FFFF)));
        assert_eq!(parse_id(&Uuid::from_u128(5)), None);
    }

    #[test]
    fn the_sky_and_the_water_only_get_their_own_file() {
        let others = [PathBuf::from("a.j2c"), PathBuf::from("b.j2c")];
        for id in ENVIRONMENT {
            assert_eq!(named_texture(&id, None, &others), None, "{id}");
            let own = PathBuf::from(format!("{id}.j2c"));
            assert_eq!(named_texture(&id, Some(own.clone()), &others), Some(own));
        }
    }

    #[test]
    fn a_material_texture_gets_its_file_or_another() {
        let others = [PathBuf::from("a.j2c"), PathBuf::from("b.j2c")];
        // (chosen by its id: the same one at each request)
        assert_eq!(named_texture(&Uuid::from_u128(6), None, &others), Some(others[0].clone()));
        assert_eq!(named_texture(&Uuid::from_u128(7), None, &others), Some(others[1].clone()));
        let own = PathBuf::from("own.j2c");
        assert_eq!(named_texture(&Uuid::from_u128(7), Some(own.clone()), &others), Some(own));
        assert_eq!(named_texture(&Uuid::from_u128(7), None, &[]), None);
    }

    #[test]
    fn every_default_texture_of_the_environment_is_listed() {
        let (sky, water) = (eep::SkyFrame::default(), eep::WaterFrame::default());
        let of_the_sky = [sky.cloud_id, sky.sun_id, sky.moon_id, sky.rainbow_id, sky.halo_id];
        for id in of_the_sky.into_iter().chain([water.normal_map]) {
            assert!(id.is_nil() || ENVIRONMENT.contains(&id), "{id}");
        }
    }

    /// A lighter version of the high level than the one asked for is counted
    /// as well, not only a coarser level.
    #[test]
    fn what_is_drawn_lighter_than_asked_for_is_below_it() {
        let key = |lod, alt| {
            Some(GeomKey::Mesh {
                id: Uuid::from_u128(1),
                lod,
                alt,
            })
        };
        let lighter = |drawn| below(key(3, 1), drawn);
        assert_eq!([None, key(0, 0), key(2, 0), key(3, 3), key(3, 2)].map(lighter), [true; 5]);
        assert_eq!([key(3, 1), key(3, 0)].map(lighter), [false; 2]);
    }

    #[test]
    fn options_are_read() {
        let v = "C:/cache,net=150,n=600,turn=2.5";
        assert_eq!(option::<u32>(v, "net"), Some(150));
        assert_eq!(option::<u32>(v, "n"), Some(600));
        assert_eq!(option::<f32>(v, "turn"), Some(2.5));
        assert_eq!(option::<u32>(v, "wave"), None);
    }
}
