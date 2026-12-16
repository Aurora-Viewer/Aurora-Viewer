//! AURORA_DEMO_SKIRT: two long skirts on a pale floor, either side of our
//! avatar, for the traced indirect light on the ground under a hem
//! (AURORA_RT_GI=1). Each is a black tube that stops short of the floor,
//! closed at its top, with a fringe of cut-out strands hanging from its
//! lower edge to a few centimetres over the floor (an alpha-masked texture,
//! the holes between the strands showing what is behind): the hem of a long
//! skirt as worn on the grid, seen in third-person view with the sun behind
//! it. The left one's fringe is black, the right one's pale.
//!
//! `1`: as above. `,plain` leaves the fringes out (the tubes reach as low as
//! the strands' tips did). `,solid` makes the fringes whole cards with no
//! holes. `,clearance=<m>` sets the strands' tips over the floor (0.01 to
//! 0.5, 0.03 by default). `,worn` makes it one skirt that our avatar wears
//! (attached to its centre, so traced with the avatars), black with a black
//! fringe, or a pale one with `,pale`.
//! `,strand=<m>` sets the strands' length (0.05 to 0.8, 0.22 by default):
//! with long ones and a low sun behind, the sun reaches the floor under the
//! skirt between them. `,onesided` makes the skirt and its fringe of faces
//! drawn from outside only, as a mesh skirt is: seen from under it, they
//! are met from behind. `,sway` attaches the worn skirt to the pelvis, which
//! the stand moves at each frame, as a rigged skirt moves.
//!
//! From the start position, or AURORA_DEMO_POS="x,y" (level land, which the
//! worn skirt's floor needs: "179.5,81").

use super::{HANDLE, height, prim, shape, te};
use aurora_net::NetEvent;
use aurora_prim::params::{LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE, LL_PCODE_PROFILE_SQUARE};
use aurora_prim::{ExtraParams, TextureEntry};
use glam::{Quat, Vec3};
use std::sync::Arc;
use uuid::Uuid;

pub const FIRST_ID: u32 = 87_900;
pub const CLOTH_MESH: Uuid = Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0003_0000_0580);

/// A separate physics fixture so the original shadow scene is unchanged.
pub fn cloth() -> Option<(f32, bool)> {
    match std::env::var("AURORA_DEMO_CLOTH").as_deref() {
        Ok("short") => Some((0.30, false)),
        Ok("long") => Some((0.85, false)),
        Ok("split") => Some((0.85, true)),
        _ => None,
    }
}

pub const MANNEQUIN: Uuid = Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0003_0000_0590);

/// Optional, private fitting fixture. The source is read by the offline
/// demo only. Neither the original nor the encoded mesh goes to the grid.
pub struct Fitting {
    size: Vec3,
    // Supporting planes around a horizontal slice, in pelvis space.
    slices: Vec<[f32; 48]>,
}

impl Fitting {
    pub fn load(scene: &mut crate::scene::Scene, length: f32) -> Option<Self> {
        let path = std::env::var_os("AURORA_DEMO_CLOTH_BODY")?;
        match Self::read(scene, std::path::Path::new(&path), length) {
            Ok(fit) => Some(fit),
            Err(_) => {
                log::warn!("demo cloth: cannot load the local rigged body, using the standard fixture");
                None
            }
        }
    }

    fn read(scene: &mut crate::scene::Scene, path: &std::path::Path, length: f32) -> Result<Self, aurora_assets::AssetError> {
        use aurora_assets::{
            AssetError,
            import_mesh::{self, encode},
        };
        let bytes = std::fs::read(path).map_err(|e| AssetError::invalid(e.to_string()))?;
        let skeleton = scene
            .avatar_lib
            .skeleton
            .as_ref()
            .ok_or_else(|| AssetError::invalid("missing demo skeleton"))?;
        // As in the importer's metres override, use the rig's actual units.
        let mut source = import_mesh::collada::parse_with_meters(&bytes, skeleton, true)?;
        if source.models.len() != 1 {
            return Err(AssetError::invalid("expected one body mesh"));
        }
        let model = source.models.remove(0);
        let skin = model.skin.as_ref().ok_or_else(|| AssetError::invalid("missing skin"))?;
        let pelvis = skin
            .names
            .iter()
            .position(|n| n == "mPelvis")
            .and_then(|i| skin.inverse_bind.get(i))
            .ok_or_else(|| AssetError::invalid("missing pelvis"))?;
        let to_pelvis = *pelvis * skin.bind_shape;
        let mut slices = vec![[0.10_f32; 48]; 41];
        let normals: [Vec3; 48] = std::array::from_fn(Self::direction);
        for v in model.faces.iter().flat_map(|f| &f.vertices) {
            let p = to_pelvis.transform_point3(Vec3::from_array(v.position));
            if !p.is_finite() || p.z > 0.08 || p.z < -length - 0.04 || p.y.abs() > 0.32 {
                continue;
            }
            // Include both thighs. A closed panel bridges the gap between them.
            for (i, slice) in slices.iter_mut().enumerate() {
                let z = 0.04 - (length + 0.04) * (i as f32 / 40.0);
                if (p.z - z).abs() < 0.024 {
                    for (extent, n) in slice.iter_mut().zip(&normals) {
                        *extent = extent.max(p.dot(*n) + 0.012);
                    }
                }
            }
        }
        let size = model.size;
        let triangles = model.triangles();
        let data = encode::asset(
            &[Some(model.clone()), Some(model.clone()), Some(model.clone()), Some(model)],
            None,
            &import_mesh::process::Physics::default(),
            encode::Options {
                skin: true,
                ..Default::default()
            },
        )?;
        let header = aurora_assets::parse_mesh_header(&data)?;
        let section = header
            .skin
            .and_then(|r| aurora_assets::mesh::section_bytes(&data, r))
            .ok_or_else(|| AssetError::invalid("missing encoded weights"))?;
        let skin = aurora_assets::decode_skin(section)?;
        log::info!(
            "demo cloth: local fitting mesh, {} triangles, {} joints",
            triangles,
            skin.joint_names.len()
        );
        scene.meshes.insert_local(MANNEQUIN, Arc::new(data), header, Some(Arc::new(skin)));
        Ok(Self { size, slices })
    }

    fn direction(i: usize) -> Vec3 {
        let a = i as f32 * std::f32::consts::TAU / 48.0;
        Vec3::new(a.cos(), a.sin(), 0.0)
    }

    pub fn radius(&self, row: usize, n: Vec3) -> f32 {
        self.slices[row]
            .iter()
            .enumerate()
            .map(|(i, &d)| d / n.dot(Self::direction(i)).max(0.01))
            .fold(f32::INFINITY, f32::min)
    }

    pub fn hide_system_layers(&self, world: &mut crate::world::World) {
        let agent = world.agent_id;
        let Some(mut appearance) = world.server_appearance().cloned() else {
            return;
        };
        let Some(avatar) = world.objects.index_of_uuid(&agent).and_then(|i| world.objects.get_mut(i)) else {
            return;
        };
        let mut layers = appearance.texture_entry.or_else(|| avatar.te.clone()).unwrap_or_default();
        for (face, name, _) in crate::scene::avatar::BAKES {
            if matches!(name, "upper" | "lower" | "skirt") {
                Arc::make_mut(&mut layers).faces[face].texture = crate::scene::avatar::IMG_INVISIBLE;
            }
        }
        avatar.te = Some(layers.clone());
        avatar.shape_dirty = true;
        appearance.texture_entry = Some(layers);
        appearance.cof_version = appearance.cof_version.max(world.outfit.stepped_cof_version()).saturating_add(1);
        world.apply(NetEvent::Appearance(appearance));
        world.refresh_bakes(&agent);
    }
}

pub fn cloth_events(fitting: Option<&Fitting>) -> [NetEvent; 2] {
    let mesh = aurora_prim::SculptParams {
        texture: CLOTH_MESH,
        sculpt_type: aurora_prim::params::LL_SCULPT_TYPE_MESH,
    };
    let mut skirt = prim(
        FIRST_ID + 90,
        Vec3::ZERO,
        Quat::IDENTITY,
        Vec3::ONE,
        aurora_prim::VolumeParams {
            sculpt: Some(mesh),
            ..Default::default()
        },
        te([0.13, 0.37, 0.65, 1.0], 0, false, 0.0),
        ExtraParams {
            sculpt: Some(mesh),
            ..Default::default()
        },
        "",
    );
    skirt.parent_id = WEARER;
    skirt.state = PELVIS_POINT.rotate_right(4);
    let props = aurora_net::build::ObjectProps {
        object_id: skirt.full_id,
        name: "Demo Skirt".into(),
        full: true,
        ..Default::default()
    };
    let mut objects = vec![skirt];
    let mut properties = vec![props];
    if let Some(body) = fitting {
        let sculpt = Some(aurora_prim::SculptParams {
            texture: MANNEQUIN,
            sculpt_type: aurora_prim::params::LL_SCULPT_TYPE_MESH,
        });
        let mut worn = prim(
            FIRST_ID + 91,
            Vec3::ZERO,
            Quat::IDENTITY,
            body.size,
            aurora_prim::VolumeParams {
                sculpt,
                ..Default::default()
            },
            te([0.58, 0.65, 0.72, 1.0], 0, false, 0.0),
            ExtraParams {
                sculpt,
                ..Default::default()
            },
            "",
        );
        worn.parent_id = WEARER;
        worn.state = CENTER_POINT.rotate_right(4);
        properties.push(aurora_net::build::ObjectProps {
            object_id: worn.full_id,
            name: "Fitting mannequin".into(),
            full: true,
            ..Default::default()
        });
        objects.push(worn);
    }
    [
        NetEvent::ObjectUpdates { handle: HANDLE, objects },
        NetEvent::ObjectProperties(properties),
    ]
}

/// The floor (m), and how far over the land's highest point under it its
/// top stands.
const FLOOR: Vec3 = Vec3::new(7.0, 7.0, 0.2);
const OVER_LAND: f32 = 0.02;
/// A skirt: how wide at its hem, how high its top over the floor, and how
/// far to either side of our avatar it stands (m).
const WIDE: f32 = 0.9;
const TOP: f32 = 1.1;
const ASIDE: f32 = 1.0;
/// The fringe: how many cards go round a hem, and a strand's length (m).
const CARDS: u32 = 12;
const STRAND: f32 = 0.22;
/// The strands' tips over the floor (m).
const CLEARANCE: f32 = 0.03;
/// With `worn`: our avatar, its centre's attachment point ("Avatar Center",
/// on its root, which no animation moves), and how high that stands over
/// the floor (m): half the demo avatar's height over the land.
const WEARER: u32 = 9000;
const CENTER_POINT: u8 = 40;
const CENTER: f32 = 0.95 - OVER_LAND;
/// With `sway`: the pelvis' attachment point, which the stand moves.
const PELVIS_POINT: u8 = 10;
/// The strands: white, cut out (alpha 0 or 1), hanging the card's whole
/// height, some three fifths of its width.
pub const TEX_STRANDS: Uuid = Uuid::from_u128(0xDE40_5C12_7000_0000_0000_0000_0000_0001);

pub fn texture(id: &Uuid) -> Option<(Vec<u8>, u32, u32)> {
    (*id == TEX_STRANDS).then(|| {
        const SIDE: u32 = 64;
        // each strand and the gap after it, in texels
        const STRANDS: [(u32, u32); 8] = [(5, 3), (4, 4), (6, 2), (3, 4), (7, 3), (4, 3), (5, 4), (4, 3)];
        let mut solid = [false; SIDE as usize];
        let mut x = 0;
        for (strand, gap) in STRANDS {
            for covered in solid.iter_mut().skip(x).take(strand as usize) {
                *covered = true;
            }
            x += (strand + gap) as usize;
        }
        let mut rgba = Vec::with_capacity((SIDE * SIDE * 4) as usize);
        for _ in 0..SIDE {
            for covered in solid {
                rgba.extend_from_slice(&[255, 255, 255, if covered { 255 } else { 0 }]);
            }
        }
        (rgba, SIDE, SIDE)
    })
}

/// What AURORA_DEMO_SKIRT asks for: whether the hems have a fringe, whether
/// it has holes, and its tips' height over the floor (m).
#[derive(Clone, Copy, PartialEq, Debug)]
struct Asked {
    fringe: bool,
    holes: bool,
    clearance: f32,
    worn: bool,
    pale: bool,
    strand: f32,
    onesided: bool,
    sway: bool,
}

fn asked(value: &str) -> Option<Asked> {
    let mut parts = value.split(',').map(str::trim);
    if parts.next()? != "1" {
        return None;
    }
    let rest: Vec<&str> = parts.collect();
    let clearance = rest
        .iter()
        .find_map(|p| p.strip_prefix("clearance=")?.trim().parse::<f32>().ok())
        .map_or(CLEARANCE, |m| m.clamp(0.01, 0.5));
    Some(Asked {
        fringe: !rest.contains(&"plain"),
        holes: !rest.contains(&"solid"),
        clearance,
        worn: rest.contains(&"worn"),
        pale: rest.contains(&"pale"),
        strand: rest
            .iter()
            .find_map(|p| p.strip_prefix("strand=")?.trim().parse::<f32>().ok())
            .map_or(STRAND, |m| m.clamp(0.05, 0.8)),
        onesided: rest.contains(&"onesided"),
        sway: rest.contains(&"sway"),
    })
}

/// Where our avatar stands, and the start view's heading.
fn place() -> Vec3 {
    std::env::var("AURORA_DEMO_POS")
        .ok()
        .map(|v| v.split(',').filter_map(|s| s.trim().parse::<f32>().ok()).collect::<Vec<_>>())
        .filter(|p| p.len() >= 2)
        .map_or(Vec3::new(132.0, 126.0, 0.0), |p| Vec3::new(p[0], p[1], 0.0))
}

fn look() -> Vec3 {
    Vec3::new(0.8, 0.4, 0.0).normalize()
}

/// With `worn`: the view, from before the hem on the side its shadow falls
/// with the sun ahead (`AURORA_DEMO_SUN=27,30`), down at the hem and the
/// floor before it, as a third-person view close behind an avatar.
pub fn view() -> Option<(Vec3, Vec3)> {
    if cloth().is_some() {
        let p = place();
        let at = p + Vec3::Z * (height(p.x, p.y) + 0.73);
        return Some((at + Vec3::new(-1.75, -0.66, 0.22), at));
    }
    let asked = std::env::var("AURORA_DEMO_SKIRT").ok().as_deref().and_then(asked)?;
    if !asked.worn {
        return None;
    }
    let at = place();
    let at = Vec3::new(at.x, at.y, height(at.x, at.y) + OVER_LAND);
    let look = look();
    let side = Vec3::new(-look.y, look.x, 0.0);
    Some((at - look * 2.0 + side * 0.35 + Vec3::Z * 1.3, at - look * 0.65 + Vec3::Z * 0.05))
}

pub fn events() -> Vec<NetEvent> {
    let Some(Asked {
        fringe,
        holes,
        clearance,
        worn,
        pale: pale_fringe,
        strand,
        onesided,
        sway,
    }) = std::env::var("AURORA_DEMO_SKIRT").ok().as_deref().and_then(asked)
    else {
        return Vec::new();
    };
    let eye = place();
    let look = look();
    let side = Vec3::new(-look.y, look.x, 0.0);
    // worn: the floor at our avatar's feet (the land may stand over it
    // further off); or over the land everywhere under it
    let mut land = height(eye.x, eye.y);
    if !worn {
        for x in [-0.5, 0.0, 0.5] {
            for y in [-0.5, 0.0, 0.5] {
                land = land.max(height(eye.x + x * FLOOR.x, eye.y + y * FLOOR.y));
            }
        }
    }
    let top = land + OVER_LAND;
    let square = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let round = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE, 100, 0, 0);
    // (95 % hollow: a wall a fortieth of the width)
    let tube = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE, 100, 47_500, 0);
    let pale = [0.93, 0.93, 0.95, 1.0];
    let black = [0.03, 0.03, 0.035, 1.0];
    let mut objects = vec![prim(
        FIRST_ID,
        Vec3::new(eye.x, eye.y, top - FLOOR.z * 0.5),
        Quat::IDENTITY,
        if worn { Vec3::new(4.0, 4.0, FLOOR.z) } else { FLOOR },
        square,
        te(pale, 0, false, 0.0),
        ExtraParams::default(),
        "",
    )];
    let mut id = FIRST_ID + 1;
    // the tube's lower edge: where the strands hang from, a little under
    // their roots, or as low as their tips without them
    let hem = if fringe { clearance + strand - 0.04 } else { clearance };
    // each skirt: where it stands from our avatar, and its strands' colour
    let skirts: Vec<(Vec3, [f32; 4])> = if worn {
        vec![(Vec3::ZERO, if pale_fringe { pale } else { black })]
    } else {
        vec![(side * -ASIDE, black), (side * ASIDE, pale)]
    };
    for (aside, strands) in skirts {
        // a part of the skirt, by its place over the floor at the skirt's
        // middle: standing on the floor, or worn at the pelvis
        let mut part = |at: Vec3, rot: Quat, scale: Vec3, volume: aurora_prim::VolumeParams, t: Arc<TextureEntry>| {
            let mut o = if worn {
                prim(id, at - Vec3::Z * CENTER, rot, scale, volume, t, ExtraParams::default(), "")
            } else {
                let place = Vec3::new(eye.x, eye.y, top) + aside + at;
                prim(id, place, rot, scale, volume, t, ExtraParams::default(), "")
            };
            if worn {
                o.parent_id = WEARER;
                o.state = if sway { PELVIS_POINT } else { CENTER_POINT }.rotate_right(4);
            }
            id += 1;
            objects.push(o);
        };
        let radius = WIDE * 0.5;
        // (a twentieth wider than the side of the ring: the cards cross at
        // its corners, and no light passes between them)
        let width = 2.1 * radius * (std::f32::consts::PI / CARDS as f32).tan();
        // a card's faces are its x sides; one-sided, only the one turned
        // out is there (a box's faces: 2 is its +x)
        let outside_only = |t: &mut TextureEntry| {
            if onesided {
                for (face, f) in t.faces.iter_mut().enumerate() {
                    if face != 2 {
                        f.color[3] = 0.0;
                    }
                }
            }
        };
        if onesided {
            for card in 0..CARDS {
                let a = card as f32 / CARDS as f32 * std::f32::consts::TAU;
                let out = Vec3::new(a.cos(), a.sin(), 0.0);
                let mut t = te(black, 0, false, 0.0);
                outside_only(Arc::make_mut(&mut t));
                part(
                    out * radius + Vec3::Z * (hem + (TOP - hem) * 0.5),
                    Quat::from_rotation_z(a),
                    Vec3::new(0.01, width, TOP - hem),
                    square,
                    t,
                );
            }
        } else {
            part(
                Vec3::Z * (hem + (TOP - hem) * 0.5),
                Quat::IDENTITY,
                Vec3::new(WIDE, WIDE, TOP - hem),
                tube,
                te(black, 0, false, 0.0),
            );
        }
        part(
            Vec3::Z * (TOP + 0.01),
            Quat::IDENTITY,
            Vec3::new(WIDE + 0.05, WIDE + 0.05, 0.02),
            round,
            te(black, 0, false, 0.0),
        );
        if !fringe {
            continue;
        }
        for card in 0..CARDS {
            let a = card as f32 / CARDS as f32 * std::f32::consts::TAU;
            let out = Vec3::new(a.cos(), a.sin(), 0.0);
            let mut t = te(strands, 0, false, 0.0);
            {
                let t = Arc::make_mut(&mut t);
                for f in &mut t.faces {
                    if holes {
                        f.texture = TEX_STRANDS;
                    }
                    f.offset_s = card as f32 * 0.137;
                }
                outside_only(t);
            }
            part(
                out * radius + Vec3::Z * (clearance + strand * 0.5),
                Quat::from_rotation_z(a),
                Vec3::new(0.01, width, strand),
                square,
                t,
            );
        }
    }
    log::info!(
        "skirt demo: fringe={fringe} holes={holes} worn={worn} onesided={onesided} sway={sway} clearance={clearance} m, floor top {top:.2} m, {} objects",
        objects.len()
    );
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_skirt_scene_reads_its_options() {
        assert_eq!(asked("0"), None);
        assert_eq!(
            asked("1"),
            Some(Asked {
                fringe: true,
                holes: true,
                clearance: CLEARANCE,
                worn: false,
                pale: false,
                strand: STRAND,
                onesided: false,
                sway: false
            })
        );
        assert_eq!(
            asked("1, plain ,clearance=0.2, worn"),
            Some(Asked {
                fringe: false,
                holes: true,
                clearance: 0.2,
                worn: true,
                pale: false,
                strand: STRAND,
                onesided: false,
                sway: false
            })
        );
        assert_eq!(asked("1,solid,clearance=9").map(|a| (a.holes, a.clearance)), Some((false, 0.5)));
    }
}
