// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llprimitive/object_flags.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Offline objects of the object menu scenario (AURORA_DEMO_OBJECT_MENU):
//! a scripted bell of ours with its touch and sit texts, a crate of ours
//! beside it (Link, Take multiple), and a cloud of particles another
//! resident owns (Block particle owner). They go through the same
//! ObjectUpdate, selection and task inventory paths as objects of the grid.
use super::*;

pub const BELL: u32 = 9400;
pub const CRATE: u32 = 9401;
pub const SPARKLES: u32 = 9402;

/// "Ours": move, copy, modify, owned, scripted, touch, transfer
/// (object_flags.h).
const OURS: u32 = (1 << 2) | (1 << 3) | (1 << 4) | (1 << 5) | (1 << 8) | (1 << 17);

pub fn mode() -> Option<&'static str> {
    static MODE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    MODE.get_or_init(|| std::env::var("AURORA_DEMO_OBJECT_MENU").ok()).as_deref()
}

/// The bell's touch and sit texts (its ObjectProperties).
pub fn texts(local_id: u32) -> Option<(&'static str, &'static str)> {
    (local_id == BELL).then(|| {
        (
            aurora_i18n::tr!("demo-object-menu-touch-text"),
            aurora_i18n::tr!("demo-object-menu-sit-text"),
        )
    })
}

/// The three objects in a row across `side` (a unit vector on the ground)
/// around `center` (region metres).
pub fn events(center: Vec3, side: Vec3) -> Vec<NetEvent> {
    let boxp = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let sphere = shape(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, 100, 0, 0);
    let at = |along: f32, h: f32| {
        let p = center + side * along;
        Vec3::new(p.x, p.y, floor_at(p.x, p.y) + h)
    };
    let mut bell = prim(
        BELL,
        at(2.4, 0.45),
        Quat::IDENTITY,
        Vec3::splat(0.9),
        boxp,
        te([0.545, 0.361, 0.965, 1.0], 0, false, 0.0),
        ExtraParams::default(),
        aurora_i18n::tr!("demo-object-menu-bell"),
    );
    bell.owner_id = DEMO_AGENT;
    bell.update_flags = OURS | (1 << 6) | (1 << 7);
    let mut crate_box = prim(
        CRATE,
        at(1.2, 0.35),
        Quat::from_rotation_z(0.4),
        Vec3::splat(0.7),
        boxp,
        te([0.369, 0.918, 0.831, 1.0], 0, false, 0.0),
        ExtraParams::default(),
        aurora_i18n::tr!("demo-object-menu-crate"),
    );
    crate_box.owner_id = DEMO_AGENT;
    crate_box.update_flags = OURS;
    let mut sparkles = prim(
        SPARKLES,
        at(-2.2, 1.2),
        Quat::IDENTITY,
        Vec3::splat(0.15),
        sphere,
        te([0.98, 0.75, 0.15, 1.0], 0, true, 0.2),
        ExtraParams::default(),
        "",
    );
    sparkles.owner_id = DEMO_NOVA;
    sparkles.particles = aurora_net::objects::ParticleUpdate::Set(still_particles());
    vec![NetEvent::ObjectUpdates {
        handle: HANDLE,
        objects: vec![bell, crate_box, sparkles],
    }]
}

/// Large particles resting on their emitter (a DROP pattern without
/// speed): a target the right click lands on.
fn still_particles() -> Vec<u8> {
    use aurora_prim::particles::*;
    let ufix8 = |v: f32, frac: u32| (v * (1u32 << frac) as f32) as u8;
    let ufix16 = |v: f32, frac: u32| ((v * (1u32 << frac) as f32) as u16).to_le_bytes();
    let sfix16 = |v: f32| (((v + 256.0) * 128.0) as u16).to_le_bytes();
    let mut out = Vec::with_capacity(PS_LEGACY_DATA_BLOCK_SIZE);
    out.extend_from_slice(&0xA0E0_0992u32.to_le_bytes()); // crc
    out.extend_from_slice(&0u32.to_le_bytes());
    out.push(LL_PART_SRC_PATTERN_DROP);
    out.extend_from_slice(&ufix16(0.0, 8)); // max age (forever)
    out.extend_from_slice(&ufix16(0.0, 8)); // start age
    out.push(0); // inner angle
    out.push(0); // outer angle
    out.extend_from_slice(&ufix16(0.3, 8)); // burst rate
    out.extend_from_slice(&ufix16(0.0, 8)); // burst radius
    out.extend_from_slice(&ufix16(0.0, 8)); // speed min
    out.extend_from_slice(&ufix16(0.0, 8)); // speed max
    out.push(1); // particles per burst
    for _ in 0..6 {
        out.extend_from_slice(&sfix16(0.0)); // angular velocity, acceleration
    }
    out.extend_from_slice(Uuid::nil().as_bytes()); // texture
    out.extend_from_slice(Uuid::nil().as_bytes()); // target
    let flags = LL_PART_INTERP_COLOR_MASK | LL_PART_EMISSIVE_MASK;
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&ufix16(3.0, 8)); // particle max age
    out.extend_from_slice(&[250, 190, 40, 200]); // start color (amber)
    out.extend_from_slice(&[139, 92, 246, 60]); // end color (violet)
    for _ in 0..4 {
        out.push(ufix8(1.4, 5)); // start and end scale
    }
    out
}

/// How a script of the recompile scenario ends.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Compiles {
    Yes,
    /// The mistake in its text, and what the compiler says of it.
    No(&'static str, &'static str),
    /// No copy right: skipped.
    NoCopy,
    /// SLua, so not for an LSL target: skipped.
    Luau,
}

/// A prim of the recompile scenario, with its scripts.
pub struct Scripted {
    pub local_id: u32,
    /// The root it is linked to; 0 for a root.
    parent: u32,
    name: &'static str,
    /// Region metres along the row and above the ground, or from its root.
    at: Vec3,
    scale: Vec3,
    pub scripts: Vec<(&'static str, Compiles)>,
}

/// The price list calls a function that is not there.
const PRICES: &str = "default\n{\n    state_entry()\n    {\n        llSetText(priceList(), <1.0, 1.0, 1.0>, 1.0);\n    }\n}\n";
/// The package sender lacks a semicolon.
const SENDER: &str = "default\n{\n    touch_start(integer total)\n    {\n        llSetTimerEvent(4.0)\n    }\n}\n";

/// The objects of AURORA_DEMO_OBJECT_MENU=recompile, the parts of one
/// product: a vending machine, the server that updates it and the back end
/// both talk to, each a linkset with scripts in several prims. The roots
/// come before their children.
pub fn recompiled() -> Vec<Scripted> {
    use Compiles::*;
    use aurora_i18n::tr;
    let part = |local_id, parent, name, at, scale, scripts| Scripted {
        local_id,
        parent,
        name,
        at,
        scale,
        scripts,
    };
    vec![
        part(
            9410,
            0,
            tr!("demo-recompile-machine"),
            Vec3::new(-1.4, 0.0, 0.9),
            Vec3::new(0.8, 0.8, 1.8),
            vec![(tr!("demo-recompile-sales"), Yes), (tr!("demo-recompile-machine-link"), Yes)],
        ),
        part(
            9411,
            9410,
            tr!("demo-recompile-screen"),
            Vec3::new(0.0, -0.42, 0.4),
            Vec3::new(0.6, 0.05, 0.5),
            vec![
                (tr!("demo-recompile-display"), Yes),
                (
                    tr!("demo-recompile-prices"),
                    No(PRICES, "(4, 18) : ERROR : Name not defined within scope"),
                ),
                (tr!("demo-recompile-slideshow"), NoCopy),
                (tr!("demo-recompile-menu"), Luau),
            ],
        ),
        part(
            9412,
            9410,
            tr!("demo-recompile-terminal"),
            Vec3::new(0.25, -0.42, -0.1),
            Vec3::new(0.15, 0.05, 0.2),
            vec![(tr!("demo-recompile-payment"), Yes), (tr!("demo-recompile-receipt"), Yes)],
        ),
        part(
            9420,
            0,
            tr!("demo-recompile-updater"),
            Vec3::new(0.3, 0.0, 0.6),
            Vec3::new(0.7, 0.7, 1.2),
            vec![
                (tr!("demo-recompile-update-service"), Yes),
                (tr!("demo-recompile-version-check"), Yes),
            ],
        ),
        part(
            9421,
            9420,
            tr!("demo-recompile-delivery-box"),
            Vec3::new(0.0, -0.5, -0.4),
            Vec3::new(0.4, 0.3, 0.4),
            vec![
                (tr!("demo-recompile-sender"), No(SENDER, "(5, 4) : ERROR : Syntax error")),
                (tr!("demo-recompile-packages"), Yes),
            ],
        ),
        part(
            9430,
            0,
            tr!("demo-recompile-backend"),
            Vec3::new(1.9, 0.0, 0.7),
            Vec3::new(0.9, 0.6, 1.4),
            vec![
                (tr!("demo-recompile-requests"), Yes),
                (tr!("demo-recompile-sales-log"), Yes),
                (tr!("demo-recompile-customers"), Yes),
            ],
        ),
        part(
            9431,
            9430,
            tr!("demo-recompile-relay"),
            Vec3::new(0.0, 0.0, 0.85),
            Vec3::new(0.3, 0.3, 0.3),
            vec![(tr!("demo-recompile-web-relay"), Yes)],
        ),
    ]
}

/// The roots of [`recompiled`], recompiled one after the other into one
/// window.
pub fn recompiled_roots() -> Vec<u32> {
    recompiled().iter().filter(|o| o.parent == 0).map(|o| o.local_id).collect()
}

/// The prims of [`recompiled`] in a row, as [`events`] sets its objects.
pub fn recompile_events(center: Vec3, side: Vec3) -> Vec<NetEvent> {
    let boxp = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let objects = recompiled()
        .into_iter()
        .map(|o| {
            let position = if o.parent == 0 {
                let p = center + side * o.at.x;
                Vec3::new(p.x, p.y, floor_at(p.x, p.y) + o.at.z)
            } else {
                o.at
            };
            let color = if o.parent == 0 {
                [0.545, 0.361, 0.965, 1.0]
            } else {
                [0.369, 0.918, 0.831, 1.0]
            };
            let mut prim = prim(
                o.local_id,
                position,
                Quat::IDENTITY,
                o.scale,
                boxp,
                te(color, 0, false, 0.0),
                ExtraParams::default(),
                o.name,
            );
            prim.parent_id = o.parent;
            prim.owner_id = DEMO_AGENT;
            prim.update_flags = OURS | (1 << 6);
            prim
        })
        .collect();
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each mistake stands where its message says (lines and columns from
    /// 0, as the region counts them), so that Open goes to it.
    #[test]
    fn the_recompile_scenarios_errors_point_at_their_mistake() {
        let mistakes: Vec<_> = recompiled()
            .into_iter()
            .flat_map(|o| o.scripts)
            .filter_map(|(_, c)| match c {
                Compiles::No(source, error) => Some((source, error)),
                _ => None,
            })
            .collect();
        let at = |source: &str, line: usize, column: usize| source.lines().nth(line).expect("line")[column..].to_owned();
        assert_eq!(mistakes.len(), 2);
        assert!(mistakes[0].1.starts_with("(4, 18)") && at(mistakes[0].0, 4, 18).starts_with("priceList"));
        assert!(mistakes[1].1.starts_with("(5, 4)") && at(mistakes[1].0, 5, 4) == "}");
    }

    #[test]
    fn the_recompile_scenario_has_several_objects_and_links() {
        let all = recompiled();
        assert_eq!(recompiled_roots(), [9410, 9420, 9430]);
        for (n, o) in all.iter().enumerate() {
            assert!(
                o.parent == 0 || all[..n].iter().any(|r| r.local_id == o.parent),
                "{} after its root",
                o.local_id
            );
        }
    }
}
