//! AURORA_DEMO_PARKED: a wide body low over a floor, the size of a parked
//! van, for the light under it (the traced global illumination's probes,
//! AURORA_RT_GI=1): 7 m along the start view, a 9 x 12 m slab on the ground
//! and, 0.3 m over it on four wheels, a body 2 m wide, 5 m long and 1.8 m
//! high, seen from its side.
//!
//! - `1` or `shell`: a hollow body of thin panels (a floor, a roof, four
//!   walls up to the windows' height and four posts), the sun coming in
//!   through its open windows;
//! - `solid`: one closed box;
//! - `open`: that box without its underside (its bottom face invisible), as
//!   a mesh modelled to be seen from outside and above;
//! - `balls`: no body: three spheres (1.2, 0.8 and 0.5 m across; the first
//!   a polished metal, the last a satin one) and a 0.8 m box in a row, each
//!   the clearance over the slab, for what a floor shows under a small
//!   thing that hovers (`balls,polished=0.2,clearance=0.15`);
//! - `slit`: no body: two thin sheets side by side, the clearance over the
//!   slab, with a gap of 4 mm between them across the view (`,gap=<mm>`,
//!   0.5 to 100): the sun draws a line of light through it in the sheets'
//!   shade, thinner than a pixel from the start view
//!   (`slit,clearance=1`). The sheets are turned a few degrees, so that the
//!   line crosses the screen's rows.
//!
//! `,polished` after one of them (`solid,polished`) gives the slab a PBR
//! material of roughness 0.3, or of the one given (`solid,polished=0.45`),
//! for what the floor reflects under the body (the default reflection
//! probe's share, common.wgsl `default_probe_outside`); `,metal` with it
//! makes that slab a metal, which shows nothing but what it reflects (the
//! glossy reflections' own noise and lag, `solid,polished=0.2,metal`).
//! `,clearance=0.15`
//! sets the body's height over the slab (m, 0.05 to 1): at 0.15 m about one
//! ray in a hundred from the floor under its middle sees the sky, as under
//! a low car. `,frame` hangs a chassis under the body (two rails, three
//! cross-members and two axles): seen from under it, with a clearance that
//! shows them (`solid,frame,clearance=0.7`), its bars pass before the
//! shaded floor as the view moves, and uncover it. `,round` makes the
//! wheels cylinders, which rest on the slab along a line as a tyre does:
//! the floor beside it is under the wheel's curve, a few centimetres from
//! it. `,sheet` leaves the slab without its underside, as a floor modelled
//! to be seen from above: from under the ground (`AURORA_CAMERA_LIMITS=0`)
//! the view passes through it and shows the underside of what stands on
//! it, a few centimetres from a floor the screen does not show
//! (`balls,sheet,clearance=0.05`: the soles of an avatar on such a floor).
//! `,lamps` gives the body a vehicle's own lights and two street lamps
//! beside it: one at each of its four corners and at the middle of each
//! side, low, and one 3 m up on either side. Several reach each point of
//! the slab and the body hides some of them from it: the traced lamps'
//! shadows on a still floor (`solid,frame,lamps,clearance=0.5`,
//! aurora-render rt_lights.wgsl). `,pane=<opacity>` hangs a grey
//! translucent roof, 64 m wide, 5 m over the slab: the sun reaches the
//! ground and the body through it only, so that the soft edges of the body's
//! shadow must stay between the shade and the dimmed light
//! (`solid,pane=0.95`, rt_lights.wgsl `glass_of`); `,cloudy` makes it a
//! sky's shell of clouds, high up, thick here and thin there: with
//! AURORA_DEMO_PLANTS=hedge the ground the turning view uncovers beside
//! the needles must show no bright dots. `,drive=<m/s>` drives
//! the body off along the slab from frame `DRIVE_FROM`, at that speed at 60
//! frames a second, for `DRIVE_FOR` frames: what its wheels and its shade
//! leave on the floor behind it (`solid,round,drive=3`). The slab is then
//! 60 m long and orange, so that the light it sends back and the sky's
//! tell apart, and the view follows from behind. A fast one leaves from one
//! end of the slab and stops at the other. With `,weave` it goes from side
//! to side, as one that is steered. With `,watch` the view stands beside
//! the middle of the way, and the body goes by.
//!
//! From the start position, or AURORA_DEMO_POS="x,y" (open land: "80,100").

use super::{HANDLE, MAT_PBR_METAL, height, prim, shape, te};
use aurora_net::NetEvent;
use aurora_prim::params::{
    LL_PCODE_PATH_CIRCLE, LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, LL_PCODE_PROFILE_SQUARE,
};
use aurora_prim::{ExtraParams, LightParams};
use glam::{Quat, Vec3};
use std::sync::Arc;
use uuid::Uuid;

pub const FIRST_ID: u32 = 87_750;

/// The body's width, length and height, and its clearance over the slab (m).
const BODY: Vec3 = Vec3::new(2.0, 5.0, 1.8);
const CLEARANCE: f32 = 0.3;
/// A panel's thickness (m).
const PANEL: f32 = 0.06;
/// With `balls`: where their row stands across the slab (m), on the view's
/// side of its middle: the land rises past it and can stand over the slab.
const BALLS: f32 = -2.5;
/// With `slit`: the two sheets together (m), where their gap stands across
/// the slab, and the gap's width (m).
const SHEETS: Vec3 = Vec3::new(5.0, 5.0, 0.002);
const SLIT: f32 = -2.0;
const GAP: f32 = 0.004;
/// With `slit`: how far the sheets are turned from the view's across
/// (degrees).
const SLIT_SKEW: f32 = 8.0;
/// With `pane`: the roof's width and thickness, and its height over the
/// slab (m).
const PANE: Vec3 = Vec3::new(64.0, 64.0, 0.02);
const PANE_AT: f32 = 5.0;
/// `cloudy`: that roof as a sky's shell of clouds, high up, thick here and
/// thin there.
const CLOUDS: Vec3 = Vec3::new(256.0, 256.0, 0.02);
const CLOUDS_AT: f32 = 40.0;
pub const CLOUDY: Uuid = Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0C10);

/// The clouds' texture: white, its opacity from 0.3 to 1.
pub fn clouds() -> (Vec<u8>, u32, u32) {
    const SIDE: u32 = 512;
    let hash = |x: u32, y: u32| {
        let mut h = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77);
        h = (h ^ (h >> 15)).wrapping_mul(0xC2B2_AE3D);
        ((h ^ (h >> 13)) & 0xFFFF) as f32 / 65535.0
    };
    let noise = |x: u32, y: u32, cell: u32| {
        let (cx, cy, n) = (x / cell, y / cell, SIDE / cell);
        let (fx, fy) = ((x % cell) as f32 / cell as f32, (y % cell) as f32 / cell as f32);
        let at = |i: u32, j: u32| hash((cx + i) % n + cell * 977, (cy + j) % n);
        let row = |j: u32| at(0, j) * (1.0 - fx) + at(1, j) * fx;
        row(0) * (1.0 - fy) + row(1) * fy
    };
    let mut pixels = Vec::with_capacity((SIDE * SIDE * 4) as usize);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let n = 0.5 * noise(x, y, 32) + 0.3 * noise(x, y, 8) + 0.2 * noise(x, y, 2);
            let opacity = (0.3 + 1.6 * n).clamp(0.3, 1.0);
            pixels.extend([255, 255, 255, (opacity * 255.0) as u8]);
        }
    }
    (pixels, SIDE, SIDE)
}
/// `drive`: the frame the body leaves at, and for how many it drives, or
/// fewer at a speed that takes it to the other end of its way (m) sooner.
const DRIVE_FROM: u64 = 700;
const DRIVE_FOR: u64 = 240;
const WAY: f32 = 52.0;
/// With `weave`: how far it goes to either side, and how much road a bend
/// to one side and back takes (m).
const WEAVE: f32 = 1.5;
const BEND: f32 = 30.0;
/// With `frame`: a bar's thickness (m).
const BAR: f32 = 0.07;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Variant {
    Shell,
    Solid,
    Open,
    Balls,
    Slit,
}

/// The polished slab's PBR material.
pub const POLISHED: Uuid = Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0070);

/// What AURORA_DEMO_PARKED asks for: the body, the polished slab's
/// roughness when it is, whether a chassis hangs under the body, whether
/// its wheels are round, the body's clearance over the slab (m), the
/// width of the gap between `slit`'s sheets (m), whether the slab has no
/// underside, whether lamps stand about the body, and the opacity of the
/// translucent roof over it all where there is one. `metal`: the polished
/// slab is a metal, which shows nothing but what it reflects.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Asked {
    variant: Variant,
    polished: Option<f32>,
    metal: bool,
    frame: bool,
    round: bool,
    clearance: f32,
    gap: f32,
    sheet: bool,
    lamps: bool,
    pane: Option<f32>,
    cloudy: bool,
    drive: Option<f32>,
    weave: bool,
    watch: bool,
}

fn asked(value: &str) -> Option<Asked> {
    let mut parts = value.split(',').map(str::trim);
    let variant = match parts.next()? {
        "1" | "shell" => Variant::Shell,
        "solid" => Variant::Solid,
        "open" => Variant::Open,
        "balls" => Variant::Balls,
        "slit" => Variant::Slit,
        _ => return None,
    };
    let rest: Vec<&str> = parts.collect();
    let polished = rest.iter().find_map(|p| {
        let roughness = p.strip_prefix("polished")?;
        match roughness.strip_prefix('=') {
            Some(r) => r.trim().parse::<f32>().ok().map(|r| r.clamp(0.0, 1.0)),
            None => roughness.is_empty().then_some(0.3),
        }
    });
    let clearance = rest
        .iter()
        .find_map(|p| p.strip_prefix("clearance=")?.trim().parse::<f32>().ok())
        .map_or(CLEARANCE, |m| m.clamp(0.05, 1.0));
    let gap = rest
        .iter()
        .find_map(|p| p.strip_prefix("gap=")?.trim().parse::<f32>().ok())
        .map_or(GAP, |mm| mm.clamp(0.5, 100.0) / 1000.0);
    Some(Asked {
        variant,
        polished,
        metal: rest.contains(&"metal"),
        frame: rest.contains(&"frame"),
        round: rest.contains(&"round"),
        clearance,
        gap,
        sheet: rest.contains(&"sheet"),
        lamps: rest.contains(&"lamps"),
        pane: rest
            .iter()
            .find_map(|p| p.strip_prefix("pane=")?.trim().parse::<f32>().ok())
            .map(|a| a.clamp(0.05, 0.99)),
        cloudy: rest.contains(&"cloudy"),
        drive: rest
            .iter()
            .find_map(|p| p.strip_prefix("drive=")?.trim().parse::<f32>().ok())
            .map(|speed| speed.clamp(0.1, 60.0)),
        weave: rest.contains(&"weave"),
        watch: rest.contains(&"watch"),
    })
}

fn variant() -> Option<Asked> {
    asked(&std::env::var("AURORA_DEMO_PARKED").ok()?)
}

pub fn materials() -> Option<(Uuid, aurora_assets::PbrMaterial)> {
    let asked = variant()?;
    asked.polished.map(|roughness_factor| {
        (
            POLISHED,
            aurora_assets::PbrMaterial {
                base_color_factor: [0.55, 0.56, 0.6, 1.0],
                metallic_factor: if asked.metal { 1.0 } else { 0.0 },
                roughness_factor,
                ..Default::default()
            },
        )
    })
}

/// How far along the slab the body is at `frame` (m from its middle): it
/// leaves from there, or from as far before it as its way needs.
fn driven(speed: f32, frame: u64) -> f32 {
    let way = (speed / 60.0 * DRIVE_FOR as f32).min(WAY);
    let from = (WAY * 0.5 - way).min(0.0);
    from + (speed / 60.0 * frame.saturating_sub(DRIVE_FROM) as f32).min(way)
}

/// Where the body is drawn at `frame`: behind [`driven`], as the viewer
/// eases what moves (world/motion.rs `drawable_step`), 2.4 m at 30 m/s. The
/// view goes along with what is drawn, so that the body stands still on the
/// screen and what differs from the same body at rest is its light.
fn drawn(speed: f32, frame: u64) -> f32 {
    let k = crate::world::motion::drawable_interpolant(1.0 / 60.0);
    (DRIVE_FROM..=frame.min(DRIVE_FROM + 2 * DRIVE_FOR)).fold(driven(speed, 0), |at, f| at + (driven(speed, f) - at) * k)
}

/// Where the body stands on the slab once it has driven to `along`, and
/// how it is turned: with `weave` it goes from side to side, its nose along
/// its way.
fn course(along: f32, weave: bool) -> (Vec3, Quat) {
    if !weave {
        return (Vec3::Y * along, Quat::IDENTITY);
    }
    let turn = std::f32::consts::TAU / BEND;
    let aside = WEAVE * (turn * along).sin();
    let slope = WEAVE * turn * (turn * along).cos();
    (Vec3::new(aside, along, 0.0), Quat::from_rotation_z(-slope.atan()))
}

/// The slab's width, length and thickness (m), longer where the body drives.
fn slab(drives: bool) -> Vec3 {
    Vec3::new(9.0, if drives { 60.0 } else { 12.0 }, 0.2)
}

/// The middle of the slab's top, and the way the body stands on it. A long
/// one lies over the highest land of its way, which rose through its far
/// end: a fast body ended its drive on the grass.
fn stand(variant: Variant, drives: bool) -> (Vec3, Quat) {
    let eye = std::env::var("AURORA_DEMO_POS")
        .ok()
        .map(|v| v.split(',').filter_map(|s| s.trim().parse::<f32>().ok()).collect::<Vec<_>>())
        .filter(|p| p.len() >= 2)
        .map_or(Vec3::new(132.0, 126.0, 0.0), |p| Vec3::new(p[0], p[1], 0.0));
    let look = Vec3::new(0.8, 0.4, 0.0).normalize();
    let at = eye + look * 7.0;
    // x across the body (along the view), y along it; the slit a few
    // degrees off, so that its line crosses the screen's rows wherever the
    // view settles (level with them, it fell on a row's centres or between
    // two rows from one run to the next, and showed or not)
    let skew = if variant == Variant::Slit { SLIT_SKEW.to_radians() } else { 0.0 };
    let rot = Quat::from_rotation_z(look.y.atan2(look.x) + skew);
    let half = if drives { slab(true) * 0.5 } else { Vec3::ZERO };
    let ground = (-1..=1)
        .flat_map(|x| (-30..=30).map(move |y| Vec3::new(x as f32 * half.x, y as f32 / 30.0 * half.y, 0.0)))
        .map(|local| at + rot * local)
        .map(|p| height(p.x, p.y))
        .fold(f32::MIN, f32::max);
    (Vec3::new(at.x, at.y, ground + 0.2), rot)
}

/// The view behind the body `drive` moves, at `frame`: its place and what
/// it looks at. It goes along with the body, or with `watch` stands beside
/// the middle of its way.
pub fn view(frame: u64) -> Option<(Vec3, Vec3)> {
    let asked = variant()?;
    let (middle, rot) = stand(asked.variant, asked.drive.is_some());
    if asked.watch {
        let speed = asked.drive?;
        let half_way = middle + rot * (Vec3::Y * 0.5 * (driven(speed, DRIVE_FROM) + driven(speed, DRIVE_FROM + DRIVE_FOR)));
        return Some((
            half_way + rot * Vec3::new(-6.0, 0.0, 1.6),
            half_way + rot * Vec3::new(0.0, 0.0, 0.2),
        ));
    }
    let along = Vec3::Y * drawn(asked.drive?, frame);
    Some((
        middle + rot * (along + Vec3::new(0.0, -7.0, 2.2)),
        middle + rot * (along + Vec3::new(0.0, -2.0, 0.3)),
    ))
}

/// Once a frame: moves the body `drive` asks for (nothing otherwise).
pub fn tick(frame: u64, world: &mut crate::world::World) {
    static SPEED: std::sync::LazyLock<Option<f32>> = std::sync::LazyLock::new(|| variant()?.drive);
    let Some(speed) = *SPEED else { return };
    if (DRIVE_FROM..=DRIVE_FROM + DRIVE_FOR).contains(&frame) {
        for event in objects(driven(speed, frame), true) {
            world.apply(event);
        }
    }
}

pub fn events() -> Vec<NetEvent> {
    let speed = variant().and_then(|asked| asked.drive);
    objects(speed.map_or(0.0, |speed| driven(speed, 0)), false)
}

/// The demo's objects, the body `along` metres down the slab; the body and
/// its wheels alone with `body_only`.
fn objects(along: f32, body_only: bool) -> Vec<NetEvent> {
    let Some(Asked {
        variant,
        polished,
        metal: _,
        frame,
        round,
        clearance: floor,
        gap,
        sheet,
        lamps,
        pane,
        cloudy,
        drive,
        weave,
        watch: _,
    }) = variant()
    else {
        return Vec::new();
    };
    let (middle, rot) = stand(variant, drive.is_some());
    let still = |local: Vec3| middle + rot * local;
    let (gone, turned) = course(along, weave);
    let place = |local: Vec3| still(gone + turned * local);
    let way = rot * turned;
    let grey = [0.55, 0.56, 0.6, 1.0];
    let paint = [0.85, 0.86, 0.9, 1.0];
    let tyre = [0.08, 0.08, 0.09, 1.0];
    // (the last: without its bottom face)
    let slab_colour = if drive.is_some() { [0.85, 0.5, 0.2, 1.0] } else { grey };
    let mut boxes = vec![(Vec3::new(0.0, 0.0, -0.1), slab(drive.is_some()), slab_colour, sheet)];
    let wheel = floor + 0.3;
    let wheels = [(-1.0, -1.7), (1.0, -1.7), (-1.0, 1.7), (1.0, 1.7)].map(|(x, y)| Vec3::new(x * 0.85, y, wheel * 0.5));
    let body = !matches!(variant, Variant::Balls | Variant::Slit);
    if body && !round {
        boxes.extend(wheels.map(|at| (at, Vec3::new(0.25, wheel, wheel), tyre, false)));
    }
    if body && frame {
        // the rails and the cross-members just under the body, the axles at
        // the wheels' middle
        let under = floor - BAR * 0.5;
        for x in [-0.5, 0.5] {
            boxes.push((Vec3::new(x, 0.0, under), Vec3::new(BAR, BODY.y - 0.4, BAR), tyre, false));
        }
        for y in [-1.2, 0.0, 1.2] {
            boxes.push((Vec3::new(0.0, y, under - BAR), Vec3::new(BODY.x - 0.3, BAR, BAR), tyre, false));
        }
        for y in [-1.7, 1.7] {
            boxes.push((Vec3::new(0.0, y, wheel * 0.5), Vec3::new(1.45, BAR, BAR), tyre, false));
        }
    }
    let roof = floor + BODY.z;
    match variant {
        Variant::Solid | Variant::Open => {
            boxes.push((Vec3::new(0.0, 0.0, floor + BODY.z * 0.5), BODY, paint, variant == Variant::Open));
        }
        Variant::Shell => {
            let wall = 0.9;
            boxes.push((
                Vec3::new(0.0, 0.0, floor + PANEL * 0.5),
                Vec3::new(BODY.x, BODY.y, PANEL),
                paint,
                false,
            ));
            boxes.push((
                Vec3::new(0.0, 0.0, roof - PANEL * 0.5),
                Vec3::new(BODY.x, BODY.y, PANEL),
                paint,
                false,
            ));
            for side in [-1.0, 1.0] {
                boxes.push((
                    Vec3::new(side * (BODY.x - PANEL) * 0.5, 0.0, floor + wall * 0.5),
                    Vec3::new(PANEL, BODY.y, wall),
                    paint,
                    false,
                ));
                boxes.push((
                    Vec3::new(0.0, side * (BODY.y - PANEL) * 0.5, floor + wall * 0.5),
                    Vec3::new(BODY.x, PANEL, wall),
                    paint,
                    false,
                ));
                for end in [-1.0, 1.0] {
                    boxes.push((
                        Vec3::new(side * (BODY.x - 0.1) * 0.5, end * (BODY.y - 0.1) * 0.5, floor + BODY.z * 0.5),
                        Vec3::new(0.1, 0.1, BODY.z),
                        paint,
                        false,
                    ));
                }
            }
        }
        Variant::Balls => boxes.push((Vec3::new(BALLS, 0.9, floor + 0.4), Vec3::splat(0.8), paint, false)),
        Variant::Slit => {
            let sheet = (SHEETS.x - gap) * 0.5;
            for side in [-1.0, 1.0] {
                boxes.push((
                    Vec3::new(SLIT + side * (sheet + gap) * 0.5, 0.0, floor),
                    Vec3::new(sheet, SHEETS.y, SHEETS.z),
                    paint,
                    false,
                ));
            }
        }
    }
    let square = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    // a cylinder's axis is its z: laid along the axle, across the body
    let axle = way * Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    let cylinder = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE, 100, 0, 0);
    let first = FIRST_ID + boxes.len() as u32;
    // what is not a box: the round wheels, or the spheres
    let rounded: Vec<_> = if variant == Variant::Balls {
        let sphere = shape(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, 100, 0, 0);
        [
            (-2.4, 1.2, Some(MAT_PBR_METAL[0])),
            (-0.6, 0.8, None),
            (2.2, 0.5, Some(MAT_PBR_METAL[1])),
        ]
        .into_iter()
        .zip(first..)
        .map(|((y, across, metal), id)| {
            let extra = ExtraParams {
                render_materials: metal.into_iter().flat_map(|mat| (0..6).map(move |face| (face, mat))).collect(),
                ..Default::default()
            };
            let colour = if metal.is_some() { [1.0; 4] } else { paint };
            let at = place(Vec3::new(BALLS, y, floor + across * 0.5));
            prim(id, at, rot, Vec3::splat(across), sphere, te(colour, 0, false, 0.0), extra, "")
        })
        .collect()
    } else if round {
        wheels
            .into_iter()
            .zip(first..)
            .map(|(at, id)| {
                let scale = Vec3::new(wheel, wheel, 0.25);
                prim(
                    id,
                    place(at),
                    axle,
                    scale,
                    cylinder,
                    te(tyre, 0, false, 0.0),
                    ExtraParams::default(),
                    "",
                )
            })
            .collect()
    } else {
        Vec::new()
    };
    // a vehicle's own lights and two street lamps beside it: at the body's
    // four corners, at the middle of each side, and 3 m up on either side
    let lights: Vec<_> = if lamps {
        let sphere = shape(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, 100, 0, 0);
        let (x, y, low) = (BODY.x * 0.5 + 0.1, BODY.y * 0.5 + 0.1, floor + 0.4);
        [
            (Vec3::new(-x, -y, low), 5.0),
            (Vec3::new(x, -y, low), 5.0),
            (Vec3::new(-x, y, low), 5.0),
            (Vec3::new(x, y, low), 5.0),
            (Vec3::new(-x - 0.4, 0.0, floor + 1.0), 5.0),
            (Vec3::new(x + 0.4, 0.0, floor + 1.0), 5.0),
            (Vec3::new(-3.0, -1.5, 3.0), 8.0),
            (Vec3::new(3.0, 1.5, 3.0), 8.0),
        ]
        .into_iter()
        .zip(first + rounded.len() as u32..)
        .map(|((local, radius), id)| {
            let extra = ExtraParams {
                light: Some(LightParams {
                    color: [1.0, 0.9, 0.75, 1.0],
                    radius,
                    cutoff: 0.0,
                    falloff: 0.75,
                }),
                ..Default::default()
            };
            prim(
                id,
                place(local),
                Quat::IDENTITY,
                Vec3::splat(0.06),
                sphere,
                te([1.0, 0.9, 0.75, 1.0], 0, true, 0.3),
                extra,
                "",
            )
        })
        .collect()
    } else {
        Vec::new()
    };
    let pane = pane.map(|alpha| {
        prim(
            first + (rounded.len() + lights.len()) as u32,
            still(Vec3::new(0.0, 0.0, if cloudy { CLOUDS_AT } else { PANE_AT })),
            rot,
            if cloudy { CLOUDS } else { PANE },
            square,
            {
                let mut entry = te([0.5, 0.5, 0.5, alpha], 0, false, 0.0);
                if cloudy {
                    for face in &mut Arc::make_mut(&mut entry).faces {
                        face.texture = CLOUDY;
                    }
                }
                entry
            },
            ExtraParams::default(),
            "",
        )
    });
    // (the slab before them and the roof after them stand)
    let moving = boxes.len() + rounded.len() + lights.len();
    let objects = boxes
        .into_iter()
        .zip(FIRST_ID..)
        .map(|((local, scale, color, open), id)| {
            let mut entry = te(color, 0, false, 0.0);
            if open {
                // a box's bottom face
                Arc::make_mut(&mut entry).faces[5].color[3] = 0.0;
            }
            // (the first box is the slab)
            let extra = ExtraParams {
                render_materials: if polished.is_some() && id == FIRST_ID {
                    (0..6).map(|face| (face, POLISHED)).collect()
                } else {
                    Vec::new()
                },
                ..Default::default()
            };
            let (at, turned) = if id == FIRST_ID { (still(local), rot) } else { (place(local), way) };
            prim(id, at, turned, scale, square, entry, extra, "")
        })
        .chain(rounded)
        .chain(lights)
        .chain(pane)
        .enumerate()
        .filter(|(i, _)| !body_only || (*i > 0 && *i < moving))
        .map(|(_, object)| object)
        .collect();
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_body_and_the_slab_are_read_from_the_value() {
        let plain = |variant| Asked {
            variant,
            polished: None,
            metal: false,
            frame: false,
            round: false,
            clearance: CLEARANCE,
            gap: GAP,
            sheet: false,
            lamps: false,
            pane: None,
            cloudy: false,
            drive: None,
            weave: false,
            watch: false,
        };
        let solid = plain(Variant::Solid);
        assert_eq!(asked("1"), Some(plain(Variant::Shell)));
        assert_eq!(asked(" solid "), Some(solid));
        let polished = |roughness| Some(roughness);
        assert_eq!(
            asked("open, polished"),
            Some(Asked {
                polished: polished(0.3),
                ..plain(Variant::Open)
            })
        );
        assert_eq!(
            asked("solid,polished=0.6"),
            Some(Asked {
                polished: polished(0.6),
                ..solid
            })
        );
        assert_eq!(
            asked("solid,polished=7"),
            Some(Asked {
                polished: polished(1.0),
                ..solid
            })
        );
        assert_eq!(
            asked("solid,polished=0.2, metal"),
            Some(Asked {
                polished: polished(0.2),
                metal: true,
                ..solid
            })
        );
        assert_eq!(asked("solid,metallic"), Some(solid));
        assert_eq!(asked("solid,polished=x"), Some(solid));
        assert_eq!(asked("solid,polishedfloor"), Some(solid));
        assert_eq!(asked("solid,frame"), Some(Asked { frame: true, ..solid }));
        assert_eq!(asked("solid, round"), Some(Asked { round: true, ..solid }));
        assert_eq!(asked("solid,rounded"), Some(solid));
        assert_eq!(asked("solid, lamps"), Some(Asked { lamps: true, ..solid }));
        assert_eq!(asked("solid,pane=0.95"), Some(Asked { pane: Some(0.95), ..solid }));
        assert_eq!(
            asked("solid,pane=0.95,cloudy"),
            Some(Asked {
                pane: Some(0.95),
                cloudy: true,
                ..solid
            })
        );
        assert_eq!(asked("solid,drive=3"), Some(Asked { drive: Some(3.0), ..solid }));
        let watched = Some(Asked {
            drive: Some(3.0),
            watch: true,
            ..solid
        });
        assert_eq!(asked("solid,drive=3,watch"), watched);
        assert_eq!((driven(3.0, 700), driven(3.0, 720), driven(3.0, 5000)), (0.0, 1.0, 12.0));
        // (a fast one leaves from one end of the slab and stops at the other)
        assert_eq!((driven(30.0, 0), driven(30.0, 760), driven(30.0, 5000)), (-26.0, 4.0, 26.0));
        // (what is drawn follows it, and is there once it has stood)
        assert_eq!(drawn(30.0, 0), -26.0);
        assert!((driven(30.0, 760) - drawn(30.0, 760) - 2.36).abs() < 0.05);
        assert!((drawn(30.0, 1000) - 26.0).abs() < 1e-3);
        assert_eq!(
            asked("solid,drive=3,weave"),
            Some(Asked {
                drive: Some(3.0),
                weave: true,
                ..solid
            })
        );
        assert_eq!(course(4.0, false), (Vec3::Y * 4.0, Quat::IDENTITY));
        for along in [0.0f32, 3.0, 11.0] {
            let (at, turned) = course(along, true);
            let ahead = (course(along + 0.01, true).0 - at).normalize();
            assert!((turned * Vec3::Y).dot(ahead) > 0.9999, "{along}: {ahead}");
        }
        assert_eq!(asked("solid,pane=3"), Some(Asked { pane: Some(0.99), ..solid }));
        assert_eq!(asked("solid,pane"), Some(solid));
        assert_eq!(asked("solid,lamp"), Some(solid));
        assert_eq!(
            asked("solid, frame ,polished=0.5, clearance=0.7"),
            Some(Asked {
                polished: polished(0.5),
                frame: true,
                clearance: 0.7,
                ..solid
            })
        );
        assert_eq!(asked("solid,clearance=0.15"), Some(Asked { clearance: 0.15, ..solid }));
        // out of what a body stands at, or no number: held, or the default
        assert_eq!(asked("solid,clearance=9"), Some(Asked { clearance: 1.0, ..solid }));
        assert_eq!(asked("solid,clearance=0"), Some(Asked { clearance: 0.05, ..solid }));
        assert_eq!(asked("solid,clearance=low"), Some(solid));
        assert_eq!(
            asked("balls,polished=0.2"),
            Some(Asked {
                polished: polished(0.2),
                ..plain(Variant::Balls)
            })
        );
        assert_eq!(
            asked("balls,sheet,clearance=0.05"),
            Some(Asked {
                clearance: 0.05,
                sheet: true,
                ..plain(Variant::Balls)
            })
        );
        assert_eq!(asked("slit"), Some(plain(Variant::Slit)));
        assert_eq!(
            asked("slit,gap=20,clearance=1"),
            Some(Asked {
                clearance: 1.0,
                gap: 0.02,
                ..plain(Variant::Slit)
            })
        );
        assert_eq!(
            asked("slit,gap=0"),
            Some(Asked {
                gap: 0.0005,
                ..plain(Variant::Slit)
            })
        );
        assert_eq!(asked("polished"), None);
        assert_eq!(asked(""), None);
    }
}
