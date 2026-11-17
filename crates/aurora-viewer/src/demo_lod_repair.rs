//! AURORA_DEMO_LOD_REPAIR=1: meshes whose levels of detail are poorly made,
//! each drawn as uploaded and with its levels replaced by generated ones
//! (the "Repair poor levels of detail" and "Lighten dense meshes seen from
//! a distance" settings, scene/meshes.rs).
//!
//! One shape, a knot of 51,200 triangles on a round base (a second face),
//! as three mesh assets with the faults `aurora_assets::mesh_lod::repair`
//! looks for:
//! - **collapsed** (orange): its medium, low and lowest levels are two
//!   triangles a face, as a creator leaves them to lower the land impact;
//! - **heavy** (blue): its four levels are the high level again;
//! - **wrong shape** (green): its medium, low and lowest levels have a fair
//!   number of triangles (a tenth of the high level) and another shape, a
//!   bumpy ball in place of the knot.
//!
//! Four rows stand along the start view, at the distances the high
//! (6.5 m), medium (10 m), low (36 m) and lowest (71 m) levels are drawn at
//! with the default level of detail factor (2), a farther row higher in
//! the view (`AURORA_DEMO_POS=100,100` is clear of the plaza). In each row,
//! from the left: the collapsed mesh as uploaded, the same repaired, the
//! heavy mesh as uploaded, the same repaired, the mesh of the wrong shape
//! as uploaded, the same repaired. The copies "as uploaded" are meshes held
//! in memory, which are never repaired nor lightened;
//! `MeshStreamer::repair_local` lets the three others through.
//!
//! To look at: in the three far rows, the orange knot of the left is a
//! flat sheet, the one next to it keeps its shape; the two blue ones look
//! the same, with far fewer triangles on the right; the green one is a
//! ball, and a knot again next to it. In the near row the six knots look
//! the same: the second, the fourth and the sixth are drawn from the
//! lighter version of their high level (the objects stand where
//! `scene::high_far` has it drawn). The counts are written to the log at
//! frames 420, 700 and 900 (`demo lod repair:`).
//!
//! `AURORA_DEMO_LOD_REPAIR=switch` also turns the two settings off at
//! frame 600 and on again at frame 780, as the switches of
//! `AURORA_LOD_REPAIR_BAR` do: at frame 700 the three repaired columns are
//! drawn as uploaded (two flat sheets, two heavy knots, two balls in the
//! far rows), at frame 900 they are repaired again. It presses the bar's
//! buttons too: at frame 620 the nine objects of these three columns in the
//! far rows flash (strongest around frame 692 at 60 frames a second), at
//! frame 960 the three of the near row drawn from a lighter high level
//! (frame 1032).

use super::*;
use aurora_assets::import_mesh::{self, Face, Model, Vertex, encode};

const COLLAPSED_PLAIN: Uuid = Uuid::from_u128(0xD0D0_C0DE_10D0_0000_0000_0000_0000_0001);
const COLLAPSED: Uuid = Uuid::from_u128(0xD0D0_C0DE_10D0_0000_0000_0000_0000_0002);
const HEAVY_PLAIN: Uuid = Uuid::from_u128(0xD0D0_C0DE_10D0_0000_0000_0000_0000_0003);
const HEAVY: Uuid = Uuid::from_u128(0xD0D0_C0DE_10D0_0000_0000_0000_0000_0004);
const MISSHAPEN_PLAIN: Uuid = Uuid::from_u128(0xD0D0_C0DE_10D0_0000_0000_0000_0000_0005);
const MISSHAPEN: Uuid = Uuid::from_u128(0xD0D0_C0DE_10D0_0000_0000_0000_0000_0006);
const LOCAL_ID: u32 = 9_860;
const ARRIVE_FRAME: u64 = 120;
const REPORT_FRAMES: [u64; 3] = [420, 700, 900];
/// `switch`: the frames the setting is turned off, then on again.
const SWITCH_FRAMES: [u64; 2] = [600, 780];
const REVEAL_FRAME: u64 = 620;
const LIGHT_REVEAL_FRAME: u64 = 960;
/// Distances of the rows: the high, medium, low and lowest levels of an
/// object of this size at a level of detail factor of 2 (`scene::lod_for`).
const ROWS: [f32; 4] = [6.5, 10.0, 36.0, 71.0];
/// How high each row stands over the horizontal look, in radians: a far
/// row shows above the nearer ones.
const RISE: [f32; 4] = [0.0, 0.14, 0.25, 0.32];
/// Size of the objects against the shape as modelled (3.2 m across).
const SCALE: f32 = 0.33;

fn on() -> bool {
    std::env::var("AURORA_DEMO_LOD_REPAIR").is_ok_and(|v| !matches!(v.trim(), "" | "0"))
}

fn switching() -> bool {
    std::env::var("AURORA_DEMO_LOD_REPAIR").is_ok_and(|v| v.trim() == "switch")
}

/// The setting changes at this frame (`AURORA_DEMO_LOD_REPAIR=switch`).
pub fn switches(frame: u64) -> bool {
    SWITCH_FRAMES.contains(&frame) && switching()
}

/// A button of the bar is pressed at this frame (`switch`): the repaired
/// objects start to flash (false), or the lightened ones (true).
pub fn reveals(frame: u64) -> Option<bool> {
    match frame {
        REVEAL_FRAME => Some(false),
        LIGHT_REVEAL_FRAME => Some(true),
        _ => None,
    }
    .filter(|_| switching())
}

/// A grid of `nu` by `nv` quads over `f(u, v) -> (position, normal)`.
fn grid(material: usize, nu: u32, nv: u32, f: impl Fn(f32, f32) -> (Vec3, Vec3)) -> Face {
    let mut vertices = Vec::new();
    for j in 0..=nv {
        for i in 0..=nu {
            let (u, v) = (i as f32 / nu as f32, j as f32 / nv as f32);
            let (position, normal) = f(u, v);
            vertices.push(Vertex {
                position: position.to_array(),
                normal: normal.to_array(),
                uv: [u * 8.0, v],
                joints: [0; 4],
                weights: [0.0; 4],
            });
        }
    }
    let row = nu + 1;
    let indices = (0..nv)
        .flat_map(|j| (0..nu).map(move |i| j * row + i))
        .flat_map(|a| [a, a + 1, a + row + 1, a, a + row + 1, a + row])
        .collect();
    Face {
        vertices,
        indices,
        material,
    }
}

/// A trefoil knot, a tube of 0.16 m around its curve.
fn knot() -> Face {
    knot_of(400, 64)
}

/// The knot as `nu` by `nv` quads.
fn knot_of(nu: u32, nv: u32) -> Face {
    let curve = |t: f32| {
        let r = 1.0 + 0.45 * (3.0 * t).cos();
        Vec3::new(r * (2.0 * t).cos(), r * (2.0 * t).sin(), 0.45 * (3.0 * t).sin())
    };
    grid(0, nu, nv, |u, v| {
        let t = u * std::f32::consts::TAU;
        let centre = curve(t);
        let tangent = (curve(t + 1e-3) - centre).normalize_or(Vec3::X);
        let side = tangent.cross(Vec3::Z).normalize_or(Vec3::Y);
        let up = side.cross(tangent);
        let a = v * std::f32::consts::TAU;
        let normal = side * a.cos() + up * a.sin();
        (centre + normal * 0.16, normal)
    })
}

/// The base under the knot: the side and the top of a low cylinder.
fn base() -> Face {
    grid(1, 48, 6, |u, v| {
        let a = u * std::f32::consts::TAU;
        let out = Vec3::new(a.cos(), a.sin(), 0.0);
        // up the side for half of it, then across the top to the centre
        if v < 0.5 {
            (out * 1.5 + Vec3::Z * (-0.95 + v * 0.4), out)
        } else {
            (out * (1.5 * (1.0 - v) * 2.0) + Vec3::Z * -0.75, Vec3::Z)
        }
    })
}

/// A level of the wrong shape: a bumpy ball where the knot is, with about
/// a tenth of its triangles (neither nearly empty nor heavy for
/// `repair::plan`, at any level).
fn ball() -> Face {
    grid(0, 80, 32, |u, v| {
        let (a, b) = (u * std::f32::consts::TAU, v * std::f32::consts::PI);
        let out = Vec3::new(a.cos() * b.sin(), a.sin() * b.sin(), b.cos());
        (
            out * (1.0 + 0.12 * (a * 5.0).sin() * (b * 4.0).sin()) * Vec3::new(1.4, 1.4, 0.5),
            out,
        )
    })
}

/// The two triangles a creator leaves for a level: a sheet across the box
/// of the shape, which faces the start view (the objects look along it).
fn sheet(material: usize) -> Face {
    let corner = |y: f32, z: f32, u: f32, v: f32| Vertex {
        position: [y * 0.3, y, z],
        normal: [-1.0, 0.0, 0.0],
        uv: [u, v],
        joints: [0; 4],
        weights: [0.0; 4],
    };
    let (lo, hi) = if material == 0 { (-0.6, 0.6) } else { (-0.95, -0.75) };
    Face {
        vertices: vec![
            corner(-1.5, lo, 0.0, 0.0),
            corner(1.5, lo, 1.0, 0.0),
            corner(1.5, hi, 1.0, 1.0),
            corner(-1.5, hi, 0.0, 1.0),
        ],
        indices: vec![0, 1, 2, 0, 2, 3, 0, 2, 1, 0, 3, 2],
        material,
    }
}

fn model(faces: Vec<Face>) -> Model {
    Model {
        name: "Demo LOD repair".into(),
        submodel: 0,
        faces,
        skin: None,
        center: Vec3::ZERO,
        size: Vec3::ONE,
    }
}

/// The collapsed asset or the heavy one, and the size its upload gives the
/// object.
pub(crate) fn asset(collapsed: bool) -> Result<(Vec<u8>, Vec3), aurora_assets::AssetError> {
    encoded(if collapsed {
        vec![sheet(0), sheet(1)]
    } else {
        vec![knot(), base()]
    })
}

/// The asset whose lower levels have the wrong shape, and the size of its
/// object.
pub(crate) fn misshapen() -> Result<(Vec<u8>, Vec3), aurora_assets::AssetError> {
    encoded(vec![ball(), base()])
}

/// The asset whose lower levels are the knot again with a twelfth of its
/// triangles, as a creator makes them with care; `scrambled`: with texture
/// coordinates that point anywhere, as an uploader generates them. (The
/// demo objects have no picture to show it: for the tests.)
#[cfg(test)]
pub(crate) fn mistextured(scrambled: bool) -> Result<(Vec<u8>, Vec3), aurora_assets::AssetError> {
    let mut knot = knot_of(160, 26);
    if scrambled {
        let mut k = 7u32;
        for vertex in &mut knot.vertices {
            k = k.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            vertex.uv = [(k >> 8) as f32 / 16_777_216.0 * 8.0, (k >> 4 & 0xffff) as f32 / 65_536.0];
        }
    }
    encoded(vec![knot, base()])
}

/// The knot on its base as the high level, `lower` as the three others.
fn encoded(lower: Vec<Face>) -> Result<(Vec<u8>, Vec3), aurora_assets::AssetError> {
    let mut high = model(vec![knot(), base()]);
    high.normalize()?;
    let mut lower = model(lower);
    lower.normalize_to(high.center, high.size)?;
    let size = high.size;
    let data = encode::asset(
        &[Some(lower.clone()), Some(lower.clone()), Some(lower), Some(high)],
        None,
        &import_mesh::process::Physics::default(),
        encode::Options::default(),
    )?;
    Ok((data, size))
}

/// The three assets in the scene's mesh cache, twice each; the size of the
/// objects.
fn install(scene: &mut crate::scene::Scene) -> Result<Vec3, aurora_assets::AssetError> {
    let mut size = Vec3::ONE;
    for (made, plain, repaired) in [
        (asset(true), COLLAPSED_PLAIN, COLLAPSED),
        (asset(false), HEAVY_PLAIN, HEAVY),
        (misshapen(), MISSHAPEN_PLAIN, MISSHAPEN),
    ] {
        let (data, modelled) = made?;
        size = modelled * SCALE;
        let header = aurora_assets::parse_mesh_header(&data)?;
        let data = Arc::new(data);
        scene.meshes.insert_local(plain, data.clone(), header.clone(), None);
        scene.meshes.insert_local(repaired, data, header, None);
        scene.meshes.repair_local(&repaired);
    }
    Ok(size)
}

/// The six objects of each row: `ROWS` metres along the horizontal look
/// from `pos`, spread across it from the left to the right.
fn objects(size: Vec3, pos: Vec3, look: Vec3) -> Vec<ObjectUpdate> {
    let across = Vec3::new(look.y, -look.x, 0.0);
    let columns = [
        (COLLAPSED_PLAIN, [1.0, 0.55, 0.2, 1.0], "Collapsed levels\nas uploaded"),
        (COLLAPSED, [1.0, 0.55, 0.2, 1.0], "Collapsed levels\nrepaired"),
        (HEAVY_PLAIN, [0.3, 0.6, 1.0, 1.0], "Heavy levels\nas uploaded"),
        (HEAVY, [0.3, 0.6, 1.0, 1.0], "Heavy levels\nrepaired"),
        (MISSHAPEN_PLAIN, [0.35, 0.8, 0.4, 1.0], "Wrong shape\nas uploaded"),
        (MISSHAPEN, [0.35, 0.8, 0.4, 1.0], "Wrong shape\nrepaired"),
    ];
    let mut out = Vec::new();
    for (row, distance) in ROWS.into_iter().enumerate() {
        // the same spread on screen in every row; our avatar stands in the middle
        let step = distance * 0.2;
        for (column, (mesh, color, label)) in columns.into_iter().enumerate() {
            let sculpt = SculptParams {
                texture: mesh,
                sculpt_type: LL_SCULPT_TYPE_MESH,
            };
            let mut entry = (*te(color, 0, false, 0.0)).clone();
            entry.faces[1].color = [0.55, 0.55, 0.6, 1.0];
            let side = (column as f32 - 2.5) * step;
            out.push(prim(
                LOCAL_ID + (row * columns.len() + column) as u32,
                pos + look * distance + across * side + Vec3::Z * (0.4 + distance * RISE[row].tan()),
                Quat::from_rotation_z(look.y.atan2(look.x)) * Quat::from_rotation_y(-0.5),
                size,
                aurora_prim::VolumeParams {
                    sculpt: Some(sculpt),
                    ..Default::default()
                },
                Arc::new(entry),
                ExtraParams {
                    sculpt: Some(sculpt),
                    ..Default::default()
                },
                if row == 0 { label } else { "" },
            ));
        }
    }
    out
}

/// The meshes and the objects at ARRIVE_FRAME; the counts at REPORT_FRAMES.
pub fn tick(world: &mut crate::world::World, scene: &mut crate::scene::Scene, frame: u64, (eye, forward): (Vec3, Vec3)) {
    if !on() {
        return;
    }
    if REPORT_FRAMES.contains(&frame) {
        let r = crate::scene::meshes::MeshStreamer::repairs();
        log::info!(
            "demo lod repair: frame {frame}, repair {}, {} objects drawn with a level it replaces; \
             {} levels rebuilt, {} rebuilt for their shape, {} rebuilt for their texture, {} lightened, \
             {} kept as uploaded; \
             {} triangles uploaded, {} drawn; {:.1} ms of jobs; \
             lighter high levels {}, {} objects drawn from one; {} made, {} kept as uploaded; \
             {} triangles uploaded, {} drawn; {:.1} ms of jobs",
            if scene.lod_repair { "on" } else { "off" },
            scene.lod_repair_objects().len(),
            r.rebuilt,
            r.reshaped,
            r.retextured,
            r.lightened,
            r.kept,
            r.uploaded_triangles,
            r.drawn_triangles,
            r.ms,
            if scene.lod_lighten { "on" } else { "off" },
            scene.lod_lightened_objects().len(),
            r.high_lightened,
            r.high_kept,
            r.high_uploaded_triangles,
            r.high_drawn_triangles,
            r.high_ms
        );
    }
    if frame != ARRIVE_FRAME {
        return;
    }
    let size = match install(scene) {
        Ok(size) => size,
        Err(e) => {
            log::warn!("demo lod repair: {e}");
            return;
        }
    };
    let look = Vec3::new(forward.x, forward.y, 0.0).try_normalize().unwrap_or(Vec3::X);
    log::info!("demo lod repair: frame {frame}, rows at {ROWS:?} m from {eye:.1?}");
    world.apply(NetEvent::ObjectUpdates {
        handle: HANDLE,
        objects: objects(size, eye, look),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_assets::mesh_lod::repair::{Plan, plan};

    /// The three assets have the faults the scenario is about, at every level.
    #[test]
    fn the_assets_have_the_faults_the_repair_looks_for() {
        for (made, expected) in [
            (asset(true), Plan::Rebuild),
            (asset(false), Plan::Lighten),
            (misshapen(), Plan::Check),
        ] {
            let (data, _) = made.unwrap();
            let header = aurora_assets::parse_mesh_header(&data).unwrap();
            let size = |lod: usize| header.lods[header.actual_lod(lod).unwrap()].unwrap().1;
            for lod in 0..3u8 {
                assert_eq!(plan(lod, size(usize::from(lod)), size(3)), expected, "level {lod}");
            }
        }
    }

    /// Each row stands where its level is drawn, for the size of the objects.
    #[test]
    fn the_rows_stand_at_the_distances_of_their_levels() {
        let (_, size) = asset(true).unwrap();
        let radius = (size * SCALE * 0.5).length();
        let fov = 60f32.to_radians();
        for (distance, level) in ROWS.into_iter().zip([3u8, 2, 1, 0]) {
            assert_eq!(crate::scene::lod_for(radius, distance, 2.0, fov), level, "{distance} m");
        }
        // the near row is drawn from the lighter version of the high level
        assert!(crate::scene::high_far(radius, ROWS[0], 2.0, fov));
    }

    /// The high level of both assets is dense enough for a lighter version.
    #[test]
    fn the_high_level_is_dense() {
        for collapsed in [true, false] {
            let (data, _) = asset(collapsed).unwrap();
            let header = aurora_assets::parse_mesh_header(&data).unwrap();
            let high = header.lods[header.actual_lod(3).unwrap()].unwrap().1;
            assert_eq!(plan(3, high, high), Plan::Lighten);
        }
    }
}
