//! Which objects ride the wind's sea, and the sea under their hull
//! (movement/water_ride.rs keeps their rides). A physical linkset root
//! floating at the region water rides: its hull is its prims reaching down
//! to the water (`hull_box`), the sea is read over its whole footprint
//! (`hull_points`) through the same
//! `surface_level` as our avatar's float and the visual contacts, so it
//! meets the drawn waves, the sheltered water included, and it turns about
//! its waterline. What stands still (a house, a pier) never rides: it
//! shelters the water instead (water_shelter.rs).

use super::Scene;
use crate::frame_par::Grain;
use crate::movement::water_ride::{
    HULL_POINTS, Hull, HullBox, HullSea, box_reach, fit_hull, footprint, hull_box, hull_points, waterline_pivot,
};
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

/// A floating hull this frame: its root's id, place and turn, its boxes in
/// the root's frame (`hull_box`), the still water's level there and its
/// heading.
struct Afloat {
    id: uuid::Uuid,
    root: Vec3,
    turn: glam::Quat,
    hull: HullBox,
    level: f32,
    forward: Vec2,
    /// Its half size along `forward` and across it (`footprint`).
    flat: Vec2,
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
        let now = Instant::now();
        let mut near: Vec<(f32, usize, Vec3, glam::Quat)> = world
            .objects
            .iter()
            .filter(|(_, o)| {
                o.parent_id == 0 && !o.is_avatar() && !o.is_attachment() && o.update_flags & crate::build::edits::FLAGS_USE_PHYSICS != 0
            })
            .filter_map(|(i, _)| {
                let (p, r, _) = Scene::object_transform_raw(world, i, now, 0, None)?;
                let d = p.truncate().distance_squared(eye.truncate());
                (d < RANGE * RANGE).then_some((d, i, p, r))
            })
            .collect();
        near.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        world.water_ride.candidates = near
            .into_iter()
            .take(MAX_RIDERS)
            .filter_map(|(_, i, p, r)| {
                // (the region's water where the ground grid has none: by
                // the linkset's lowest prim alone, a deep keel was the hull)
                let level = ground.sample(p.truncate()).map_or(world.main_water_height(), |g| g[1]);
                Some((world.objects.get(i)?.full_id, linkset_hull(world, i, p, r, Some(level))?))
            })
            .collect();
    }
    let now = Instant::now();
    let mut afloat = Vec::new();
    for &(id, hull) in &world.water_ride.candidates {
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
        // the hull's box (`hull_box`: a boat whose root is a small prim
        // still rides on its length and beam)
        let middle = p + r * hull.centre;
        // floating: its bottom at the water or a little under it, and its
        // centre not deep down (a wreck, a submarine)
        if middle.z - box_reach(r, hull.half) > level + 0.5 || middle.z < level - 4.0 {
            continue;
        }
        let (forward, flat) = footprint(r, hull.half);
        afloat.push(Afloat {
            id: o.full_id,
            root: p,
            turn: r,
            hull,
            level,
            forward,
            flat,
        });
    }
    // the sea under each hull, over its whole footprint (with the hull's
    // place in `afloat`: each sea goes to its own boat)
    let barrel = |p: Vec2| aurora_render::water_barrel::heights(sea, p).map_or(0.0, |h| h.float);
    let under: Vec<(usize, HullSea)> = crate::frame_par::filter_map_indexed(&afloat, HULL_GRAIN, |i, a| {
        let side = a.forward.perp();
        let c = (a.root + a.turn * a.hull.centre).truncate();
        let sea_at = |q: Vec2| {
            let ground_z = ground.sample(q).map_or(a.level - 20.0, |g| g[0]);
            let at = ground.sea_point(q, sea, a.level - ground_z);
            aurora_render::water_effects::surface_level(q, time, settings, sea, a.level, &at) - a.level
        };
        let mut samples = [(0.0, 0.0, 0.0); HULL_POINTS];
        let mut n = 0;
        for (along, across) in hull_points(a.flat).take(HULL_POINTS) {
            samples[n] = (along, across, sea_at(c + a.forward * along + side * across));
            n += 1;
        }
        let mut under = fit_hull(&samples[..n]);
        // (the curling wave holds it up apart from its heave: `Rides::lift`)
        under.heave -= barrel(c);
        Some((i, under))
    });
    let mut targets = Vec::new();
    let mut hulls = Vec::new();
    for (i, under) in under {
        let a = &afloat[i];
        // (turning about its waterline under the hull's middle, not the
        // middle of the linkset's box: a mast set that metres up)
        let pivot = waterline_pivot(a.root, a.turn, a.hull.centre, a.hull.half, a.level);
        // (along `forward` and across it: `motions` goes by its long side)
        let size = Hull {
            length: 2.0 * a.flat.x,
            beam: 2.0 * a.flat.y,
        };
        let lift = barrel((a.root + a.turn * a.hull.centre).truncate());
        targets.push((a.id, under, a.forward.extend(0.0), pivot, size, lift));
        hulls.push((a.id, a.root, a.turn, a.hull.whole_centre, a.hull.whole_half));
    }
    let keep: Vec<_> = targets.iter().map(|t| t.0).collect();
    // what leaves the water (or is selected) eases back to flat first
    for id in world.water_ride.release(&keep, time) {
        set_riding(world, &id, false);
    }
    for (id, under, forward, pivot, size, lift) in targets {
        if world.water_ride.follow(id, time, under, forward, pivot, size) {
            set_riding(world, &id, true);
        }
        world.water_ride.lift(&id, lift);
    }
    let on = standing_on_decks(world, &hulls, now);
    world.water_ride.stand(&on, time);
}

/// The riding hulls for `standing_on_decks`: id, root position and
/// rotation, and the whole linkset's box (centre and half size) in the
/// root's frame.
type Decks = [(uuid::Uuid, Vec3, glam::Quat, Vec3, Vec3)];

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
        for &(id, root, r, centre, half) in hulls {
            let Some((heave, tilt, pivot)) = world.water_ride.pose(&id) else {
                continue;
            };
            // aboard: over the linkset (with a 20 cm margin; its platforms
            // and overhangs too, not only its hull), its feet from its
            // bottom to just above its top (a deck, a cabin, its roof)
            let local = r.inverse() * (feet - (root + r * centre));
            if local.x.abs() > half.x + 0.2 || local.y.abs() > half.y + 0.2 || local.z < -half.z || local.z > half.z + 0.6 {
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
