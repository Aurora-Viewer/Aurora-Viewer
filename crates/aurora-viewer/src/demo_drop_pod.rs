//! AURORA_DEMO_DROP_POD=1|open|roof: the teleport arrival effect's drop pod
//! (`crate::arrival`), with the effect forced on for the launch
//! (`AURORA_ARRIVAL_EFFECT` is not needed). A canopy stands on the plaza;
//! at frame 700 (past the loading fade) our avatar teleports (a local
//! teleport, no screen) to an open spot of the plaza and the pod comes
//! down; at frame 1000 it teleports under the canopy, where there is no
//! room for it: the rez line alone.
//! `open` keeps to the first teleport, `roof` to the second (at frame 700).
//! The log tells the site found and when our avatar shows
//! (`arrival effect: …`).

use super::*;

const CANOPY: u32 = 3_800_001;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Both,
    Open,
    Roof,
}

pub fn mode() -> Option<Mode> {
    let value = std::env::var("AURORA_DEMO_DROP_POD").ok()?;
    Some(match value.trim() {
        "open" => Mode::Open,
        "roof" => Mode::Roof,
        _ => Mode::Both,
    })
}

/// The open spot, and the one under the canopy (on the plaza).
fn open_spot() -> Vec3 {
    let (x, y) = (135.0, 127.0);
    Vec3::new(x, y, floor_at(x, y))
}

fn roof_spot() -> Vec3 {
    let (x, y) = (146.0, 124.0);
    Vec3::new(x, y, floor_at(x, y))
}

/// The canopy, 3 m over the roofed spot.
pub fn tick(world: &mut crate::world::World, frame: u64) {
    if mode().is_none() || frame != 60 {
        return;
    }
    let boxp = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let canopy = prim(
        CANOPY,
        roof_spot() + Vec3::Z * 3.0,
        Quat::IDENTITY,
        Vec3::new(4.0, 4.0, 0.15),
        boxp,
        te([0.55, 0.45, 0.4, 1.0], 0, false, 0.0),
        ExtraParams::default(),
        "",
    );
    log::info!("demo drop pod: a canopy over the roofed spot");
    world.apply(NetEvent::ObjectUpdates {
        handle: HANDLE,
        objects: vec![canopy],
    });
}

/// Where our avatar teleports at `frame`, if it does: the position of its
/// middle (the floor and half its height).
pub fn teleport(frame: u64) -> Option<Vec3> {
    let spot = match (mode()?, frame) {
        (Mode::Both | Mode::Open, 700) => open_spot(),
        (Mode::Roof, 700) | (Mode::Both, 1000) => roof_spot(),
        _ => return None,
    };
    Some(spot + Vec3::Z * 0.95)
}

/// The camera a few frames after each teleport (before the effect is
/// placed, which takes its direction from it): 10 m back from the spot and
/// looking a little up, so that the end of the fall and its trail are in
/// the picture, then the door toward the camera.
pub fn view(frame: u64) -> Option<(Vec3, Vec3)> {
    let spot = teleport(frame.checked_sub(5)?)? - Vec3::Z * 0.95;
    Some((spot + Vec3::new(-10.0, -1.5, 2.2), spot + Vec3::new(0.0, 0.0, 3.2)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_spots_are_on_the_plaza_and_apart() {
        let (open, roof) = (open_spot(), roof_spot());
        assert!(open.distance(roof) > 6.0, "the pod's dust does not reach the canopy");
        assert!(open.z.is_finite() && roof.z.is_finite());
    }
}
