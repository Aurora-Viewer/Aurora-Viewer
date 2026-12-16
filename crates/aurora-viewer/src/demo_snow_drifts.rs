//! AURORA_DEMO_SNOW_DRIFTS=1: where snow piles up (with `AURORA_SNOW` and
//! `AURORA_SNOW_LYING`, deep snow on to see it stand): a pitched roof at 35°
//! north of the arrival, its eaves 2.6 m up, and a wall 3 m west of its middle, in a
//! steady west wind. The snow slides off the roof and piles along the ground
//! under both its eaves; the wind drops a drift east of the wall, where the
//! slanted snow comes down past it (env.wgsl `snow_pile`). The roof stands
//! alone, with no walls under it: the ground under it stays bare.
//! `AURORA_DEMO_SNOW_DRIFTS=above`: the camera high over the wall and the
//! roof, looking down (with `AURORA_RAIN_DEBUG=snow`, the deeper the snow,
//! the brighter its green). `ridge`: from the south, looking up at the
//! ridge (`ridge-high`: from as high as it, along it) (with `AURORA_DEMO_POS`, my avatar nearer or farther: deep snow's
//! cells coarser with the distance).

use super::*;

const ROOF_SOUTH: u32 = 3_700_101;
const ROOF_NORTH: u32 = 3_700_102;
const WALL: u32 = 3_700_103;

/// The roof's pitch (radians, 35°: steep enough for the snow to slide off).
const PITCH: f32 = 0.61;
/// Each of its two planes' length down the slope (m).
const SLOPE: f32 = 2.4;
/// Where its ridge runs (along x), and how high above the floor.
const RIDGE: (f32, f32) = (133.0, 134.0);
const RIDGE_UP: f32 = 4.0;

pub fn enabled() -> bool {
    std::env::var_os("AURORA_DEMO_SNOW_DRIFTS").is_some()
}

fn slab(id: u32, at: Vec3, rot: Quat, size: Vec3, color: [f32; 4]) -> ObjectUpdate {
    let boxp = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    prim(id, at, rot, size, boxp, te(color, 0, false, 0.0), ExtraParams::default(), "")
}

/// One of the roof's planes: `side` -1 the south one, 1 the north one; its
/// width across the slope along y, turned about x so that it rises to the
/// ridge.
fn roof_plane(side: f32) -> (Vec3, Quat) {
    let (x, y) = RIDGE;
    let ridge = Vec3::new(x, y, floor_at(x, y) + RIDGE_UP);
    let down = Vec3::new(0.0, side * PITCH.cos(), -PITCH.sin()) * SLOPE * 0.5;
    (ridge + down, Quat::from_rotation_x(-side * PITCH))
}

/// The camera on them at frame 61, from the south-east and above (`above`:
/// high over them, looking down).
pub fn view(frame: u64) -> Option<(Vec3, Vec3)> {
    if !enabled() || frame != 61 {
        return None;
    }
    if std::env::var("AURORA_DEMO_SNOW_DRIFTS").is_ok_and(|v| v.trim() == "above") {
        let at = Vec3::new(131.0, 134.0, floor_at(131.0, 134.0));
        return Some((at + Vec3::new(0.0, -1.0, 11.0), at));
    }
    if std::env::var("AURORA_DEMO_SNOW_DRIFTS").is_ok_and(|v| v.trim() == "ridge") {
        // from the south, a little under the ridge, looking up the south
        // plane at it (with AURORA_DEMO_POS, my avatar nearer or farther:
        // deep snow's cells there finer or coarser)
        let (x, y) = RIDGE;
        let at = Vec3::new(x, y, floor_at(x, y) + RIDGE_UP);
        return Some((at + Vec3::new(-1.5, -4.5, -0.6), at));
    }
    if std::env::var("AURORA_DEMO_SNOW_DRIFTS").is_ok_and(|v| v.trim() == "ridge-high") {
        // the same, from as high as the ridge, along it
        let (x, y) = RIDGE;
        let at = Vec3::new(x, y, floor_at(x, y) + RIDGE_UP);
        return Some((at + Vec3::new(-5.0, -2.0, 0.3), at + Vec3::new(1.0, 0.0, 0.0)));
    }
    let at = Vec3::new(131.0, 133.5, floor_at(131.0, 133.5) + 0.5);
    Some((at + Vec3::new(5.0, -7.0, 2.5), at))
}

pub fn tick(world: &mut crate::world::World, frame: u64) {
    if !enabled() || frame != 60 {
        return;
    }
    let roof = [0.45, 0.3, 0.25, 1.0];
    let (south, south_rot) = roof_plane(-1.0);
    let (north, north_rot) = roof_plane(1.0);
    let size = Vec3::new(4.0, SLOPE, 0.1);
    let wall_at = Vec3::new(128.5, 134.0, floor_at(128.5, 134.0) + 0.75);
    let objects = vec![
        slab(ROOF_SOUTH, south, south_rot, size, roof),
        slab(ROOF_NORTH, north, north_rot, size, roof),
        slab(WALL, wall_at, Quat::IDENTITY, Vec3::new(0.3, 3.0, 1.5), [0.6, 0.6, 0.62, 1.0]),
    ];
    log::info!("demo snow drifts: a pitched roof and a wall in a west wind");
    world.apply(NetEvent::ObjectUpdates { handle: HANDLE, objects });
}

/// A steady west wind in the weather drawn (never the settings, which the
/// demo shares with the viewer's own file).
pub fn weather(now: &mut crate::weather::WeatherSettings) {
    if !enabled() {
        return;
    }
    now.wind_on = true;
    now.wind_min = 0.65;
    now.wind_max = 0.75;
    now.wind_follow_region = false;
    now.wind_from = 270.0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_roof_planes_meet_at_the_ridge_and_slope_down_to_their_eaves() {
        for side in [-1.0f32, 1.0] {
            let (centre, rot) = roof_plane(side);
            // the plane's far ends along its slope (its local y)
            let along = rot * Vec3::Y * SLOPE * 0.5;
            let (a, b) = (centre + along, centre - along);
            let (top, eave) = if a.z > b.z { (a, b) } else { (b, a) };
            assert!((top.y - RIDGE.1).abs() < 1e-3, "{side}: {top:?}");
            // the eave on its own side, 1.38 m below the ridge
            assert!((eave.y - RIDGE.1).signum() == side && (top.z - eave.z - SLOPE * PITCH.sin()).abs() < 1e-3);
        }
    }
}
