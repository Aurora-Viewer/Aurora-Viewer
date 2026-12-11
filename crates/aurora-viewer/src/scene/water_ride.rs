//! Which objects ride the wind's sea, and the sea under their hull
//! (movement/water_ride.rs keeps their rides). A physical linkset root
//! floating at the region water rides: its linkset's box is its hull, the
//! sea is read over its whole footprint (`hull_points`) through the same
//! `surface_level` as our avatar's float and the visual contacts, so it
//! meets the drawn waves, the sheltered water included, and it turns about
//! its waterline. What stands still (a house, a pier) never rides: it
//! shelters the water instead (water_shelter.rs).

use super::Scene;
use crate::frame_par::Grain;
use crate::movement::water_ride::{Hull, HullBox, HullSea, fit_hull, hull_box, hull_points, waterline_pivot};
use crate::world::World;
use aurora_render::water_sea::Sea;
use aurora_render::{WaterEffects, WaterGround};
use glam::{Vec2, Vec3};
use std::time::Instant;

/// How far from the camera objects ride (m), and how many at most.
const RANGE: f32 = 96.0;
const MAX_RIDERS: usize = 32;
/// How often the candidates are looked for again (s).
const SCAN: f32 = 0.5;
/// The hulls whose sea one thread of the frame reads at once (15 reads of
/// the sea each): a boat or two alone, a marina's on a few.
const HULL_GRAIN: Grain = Grain { chunk: 2, per_helper: 2 };

/// A floating hull this frame: its root's id, place and turn, its box in
/// the root's frame (centre, half size), the still water's level there and
/// its heading.
struct Afloat {
    id: uuid::Uuid,
    root: Vec3,
    turn: glam::Quat,
    centre: Vec3,
    half: Vec3,
    top: f32,
    level: f32,
    forward: Vec2,
}

/// Advance the rides to `time` on `sea`, around `eye`. Objects that start
/// or stop riding are touched, so the scene places them every frame while
/// they ride (`Object::render.rides_water`, sync_sets::moves_by_itself)
/// and once more at rest. `held`: the linksets selected in Edit (their
/// roots' indices), which ease back to flat while they are, so the edit
/// tools stay on what they move.
pub fn update(world: &mut World, settings: WaterEffects, sea: &Sea, ground: &WaterGround, time: f32, eye: Vec3, held: &[usize]) {
    if !settings.enabled || !settings.waves {
        for id in world.water_ride.clear() {
            set_riding(world, &id, false);
        }
        return;
    }
    // (every SCAN, found or not: with no physical object near, the usual
    // case, every object of the scene was looked through each frame)
    if !(0.0..SCAN).contains(&(time - world.water_ride.scan_at)) {
        world.water_ride.scan_at = time;
        let mut near: Vec<(f32, usize)> = world
            .objects
            .iter()
            .filter(|(_, o)| {
                o.parent_id == 0 && !o.is_avatar() && !o.is_attachment() && o.update_flags & crate::build::edits::FLAGS_USE_PHYSICS != 0
            })
            .filter_map(|(i, _)| {
                let (p, _, _) = Scene::object_transform_raw(world, i, Instant::now(), 0, None)?;
                let d = p.truncate().distance_squared(eye.truncate());
                (d < RANGE * RANGE).then_some((d, i))
            })
            .collect();
        near.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        world.water_ride.candidates = near
            .into_iter()
            .take(MAX_RIDERS)
            .filter_map(|(_, i)| {
                let (p, r, _) = Scene::object_transform_raw(world, i, Instant::now(), 0, None)?;
                let level = ground.sample(p.truncate()).map(|g| g[1]);
                Some((world.objects.get(i)?.full_id, linkset_hull(world, i, p, r, level)?))
            })
            .collect();
    }
    let now = Instant::now();
    let mut afloat = Vec::new();
    for &(id, HullBox { centre, half, top }) in &world.water_ride.candidates {
        // (by its id: the index it had at the scan may hold another object
        // since)
        let Some(i) = world.objects.index_of_uuid(&id) else {
            continue;
        };
        if held.contains(&i) {
            continue;
        }
        let Some(o) = world.objects.get(i) else {
            continue;
        };
        let Some((p, r, _)) = Scene::object_transform_raw(world, i, now, 0, None) else {
            continue;
        };
        let Some([_, level]) = ground.sample(p.truncate()) else {
            continue;
        };
        // the hull: the whole linkset's box (a boat whose root is a small
        // prim still rides on its length and beam)
        let hull = p + r * centre;
        let reach_down = (r * Vec3::X).z.abs() * half.x + (r * Vec3::Y).z.abs() * half.y + (r * Vec3::Z).z.abs() * half.z;
        // floating: its bottom at the water or a little under it, and its
        // centre not deep down (a wreck, a submarine)
        if hull.z - reach_down > level + 0.5 || hull.z < level - 4.0 {
            continue;
        }
        afloat.push(Afloat {
            id: o.full_id,
            root: p,
            turn: r,
            centre,
            half,
            top,
            level,
            forward: (r * Vec3::X).truncate().normalize_or(Vec2::X),
        });
    }
    // the sea under each hull, over its whole footprint
    let under: Vec<HullSea> = crate::frame_par::filter_map_indexed(&afloat, HULL_GRAIN, |_, a| {
        let side = a.forward.perp();
        let c = (a.root + a.turn * a.centre).truncate();
        let sea_at = |q: Vec2| {
            let ground_z = ground.sample(q).map_or(a.level - 20.0, |g| g[0]);
            let at = ground.sea_point(q, sea, a.level - ground_z);
            aurora_render::water_effects::surface_level(q, time, settings, sea, a.level, &at) - a.level
        };
        let samples: Vec<(f32, f32, f32)> = hull_points(a.half.truncate())
            .map(|(along, across)| (along, across, sea_at(c + a.forward * along + side * across)))
            .collect();
        Some(fit_hull(&samples))
    });
    let mut targets = Vec::new();
    let mut hulls = Vec::new();
    for (a, under) in afloat.iter().zip(under) {
        // (turning about its waterline under the hull's middle, not the
        // middle of its box: a mast set that metres up)
        let pivot = waterline_pivot(a.root, a.turn, a.centre, a.half, a.level);
        let size = Hull {
            length: 2.0 * a.half.x,
            beam: 2.0 * a.half.y,
        };
        targets.push((a.id, under, a.forward.extend(0.0), pivot, size));
        hulls.push((a.id, a.root, a.turn, a.centre, a.half, a.top));
    }
    let keep: Vec<_> = targets.iter().map(|t| t.0).collect();
    // what leaves the water (or is selected) eases back to flat first
    for id in world.water_ride.release(&keep, time) {
        set_riding(world, &id, false);
    }
    for (id, under, forward, pivot, size) in targets {
        if world.water_ride.follow(id, time, under, forward, pivot, size) {
            set_riding(world, &id, true);
        }
    }
    let on = standing_on_decks(world, &hulls, now);
    world.water_ride.stand(&on, time);
}

/// The riding hulls for `standing_on_decks`: id, root position and
/// rotation, the hull's centre and half size and the linkset's top in the
/// root's frame.
type Decks = [(uuid::Uuid, Vec3, glam::Quat, Vec3, Vec3, f32)];

/// The avatars standing on the deck of a riding hull (`hulls`), and how far
/// the deck carries their feet now. The simulator keeps them on its flat
/// deck; drawn, they ride with it (a seated one already does, as a child of
/// the linkset).
fn standing_on_decks(world: &World, hulls: &Decks, now: Instant) -> Vec<(uuid::Uuid, Vec3)> {
    if hulls.is_empty() {
        return Vec::new();
    }
    let mut on = Vec::new();
    // (the avatars alone, from their own list: not every object a frame)
    for (i, o) in world.objects.avatars() {
        if o.parent_id != 0 {
            continue;
        }
        let Some((p, _, _)) = Scene::object_transform_raw(world, i, now, 0, None) else {
            continue;
        };
        let feet = p - Vec3::Z * (o.scale.z.abs() * 0.5);
        for &(id, root, r, centre, half, top) in hulls {
            let Some((heave, tilt, pivot)) = world.water_ride.pose(&id) else {
                continue;
            };
            // aboard: over its hull (with a 20 cm margin), its feet from its
            // bottom to just above the linkset's top (a deck, a cabin, its
            // roof)
            let local = r.inverse() * (feet - (root + r * centre));
            let up = (r.inverse() * (feet - root)).z;
            if local.x.abs() > half.x + 0.2 || local.y.abs() > half.y + 0.2 || local.z < -half.z || up > top + 0.6 {
                continue;
            }
            // where the drawn deck takes the feet: lifted, and turned with it
            // about its waterline (movement::water_ride::place)
            on.push((
                o.full_id,
                crate::movement::water_ride::deck_shift(root + r * pivot, heave, tilt, feet),
            ));
            break;
        }
    }
    on
}

/// Mark the object riding or not and have the scene place it again.
fn set_riding(world: &mut World, id: &uuid::Uuid, riding: bool) {
    let Some(i) = world.objects.index_of_uuid(id) else {
        return;
    };
    if let Some(o) = world.objects.get_mut_untracked(i) {
        o.render.rides_water = riding;
    }
    world.objects.touch(i);
}

/// The hull of the linkset of root `idx`, at `root` turned `turn`, over
/// still water at `level` (`hull_box`, from the root and every prim linked
/// to it: their positions and rotations are the root's frame's).
fn linkset_hull(world: &World, idx: usize, root: Vec3, turn: glam::Quat, level: Option<f32>) -> Option<HullBox> {
    let o = world.objects.get(idx)?;
    let prims: Vec<(Vec3, glam::Quat, Vec3)> = std::iter::once((Vec3::ZERO, glam::Quat::IDENTITY, o.scale.abs() * 0.5))
        .chain(
            world
                .objects
                .children_of(&o.key)
                .iter()
                .filter_map(|&c| world.objects.get(c).filter(|c| !c.is_avatar()))
                .map(|c| (c.position, c.rotation, c.scale.abs() * 0.5)),
        )
        .collect();
    hull_box(&prims, root.z, turn, level)
}
