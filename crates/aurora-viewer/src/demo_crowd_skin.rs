//! AURORA_DEMO_CROWD_SKIN dresses each dancer in a dense shirt.
//! Its three faces share a twelve-joint palette. The UV seam is duplicated.

use crate::scene::anim::Rig;
use crate::scene::jobs::{self, FaceData, FaceGeom};
use aurora_assets::SkinInfo;
use aurora_render::{SkinVertex, Vertex};
use glam::Vec3;
use std::sync::OnceLock;
use std::time::Instant;

pub(super) fn local_id(k: u32) -> u32 {
    100_000 + k * 64
}

pub(super) fn origin(k: u32, n: u32, shirts: bool) -> Vec3 {
    let (x, y) = if shirts {
        let row = k / 10;
        let col = (k % 10) as f32 - (n.min(10) as f32 - 1.0) * 0.5;
        (108.0 + row as f32 * 2.0, 90.0 + col * 1.35 + (row % 3) as f32 * 0.4 - 0.4)
    } else {
        (138.0 + (k % 10) as f32 * 1.6, 132.0 + (k / 10) as f32 * 1.6)
    };
    Vec3::new(x, y, super::floor_at(x, y) + 0.84)
}

/// Exercise changing world placements as well as local joint motion.
/// The ordinary update and prediction paths drive the attachments.
pub(crate) fn motion(frame: u64, scene: &crate::scene::Scene) -> Option<aurora_net::NetEvent> {
    static MOVERS: OnceLock<Option<(Instant, Vec<Vec3>)>> = OnceLock::new();
    if !frame.is_multiple_of(6) {
        return None;
    }
    let (start, origins) = MOVERS
        .get_or_init(|| {
            let scenario = std::env::var("AURORA_DEMO_CROWD").ok()?;
            if !scenario.split(',').skip(1).any(|s| s.trim() == "moving") {
                return None;
            }
            let count = super::crowd_count()?;
            let shirts = mode().is_some();
            Some((Instant::now(), (0..count).map(|k| origin(k, count, shirts)).collect()))
        })
        .as_ref()?;
    if let Some(triangles) = levels() {
        check_levels(scene, triangles, frame);
    }
    let t = start.elapsed().as_secs_f32();
    let updates = origins
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            let phase = i as f32 * 0.7;
            let (s, c) = (t * 2.0 + phase).sin_cos();
            aurora_net::objects::TerseUpdate {
                local_id: local_id(i as u32),
                state: 0,
                is_avatar: true,
                foot_plane: None,
                position: p + Vec3::new(c, s, 0.0) * 0.18,
                velocity: Vec3::new(-s, c, 0.0) * 0.36,
                acceleration: Vec3::ZERO,
                rotation: glam::Quat::from_rotation_z(phase + 0.3 * s),
                angular_velocity: Vec3::ZERO,
                texture_entry: None,
            }
        })
        .collect();
    Some(aurora_net::NetEvent::TerseUpdates {
        handle: super::HANDLE,
        updates,
    })
}

/// The throughput tests use identical geometry at every distance. The
/// optional transition test gives the four levels different topology.
pub(crate) fn levels() -> Option<u32> {
    static HIGH: OnceLock<Option<u32>> = OnceLock::new();
    *HIGH.get_or_init(|| {
        let scenario = std::env::var("AURORA_DEMO_CROWD").ok()?;
        if !scenario.split(',').skip(1).any(|s| s.trim() == "levels") {
            return None;
        }
        mode()?;
        Some(super::crowd_worn()?.1)
    })
}

pub(crate) fn level_triangles(high: u32, lod: u8) -> u32 {
    (high >> (2 * (3 - lod))).div_ceil(800).clamp(8, 250) * 800
}

/// A full-body clip, or one held sample for comparisons of the same
/// pose across launches. This only changes the local crowd signal.
pub(crate) fn dance() -> aurora_assets::Animation {
    if let Ok(scenario) = std::env::var("AURORA_DEMO_CROWD")
        && let Some(animation) = cannonball(&scenario)
    {
        log::info!("demo crowd: Cannonball with {} joint tracks", animation.joints.len());
        return animation;
    }
    super::crowd_dance_animation()
}

fn cannonball(scenario: &str) -> Option<aurora_assets::Animation> {
    let arg = scenario
        .split(',')
        .skip(1)
        .map(str::trim)
        .find(|s| *s == "cannonball" || s.starts_with("cannonball="))?;
    let mut clip = aurora_assets::parse_animation(include_bytes!("../assets/animations/swimming/cannonball.anim")).ok()?;
    clip.looping = true;
    clip.ends_after = None;
    clip.loop_in = 0.0;
    clip.loop_out = clip.duration;
    if let Some((_, value)) = arg.split_once('=') {
        let time = value.trim().parse::<f32>().ok()?;
        if !(0.0..=clip.duration).contains(&time) {
            return None;
        }
        for joint in &mut clip.joints {
            if let Some(rotation) = joint.rotation_at(time) {
                joint.rot_keys.clear();
                joint.rot_keys.push(aurora_assets::anim::RotKey { time: 0., rotation });
            }
            if let Some(position) = joint.position_at(time) {
                joint.pos_keys.clear();
                joint.pos_keys.push(aurora_assets::anim::PosKey { time: 0., position });
            }
        }
    }
    Some(clip)
}

/// Inspect the bound draws before the next batch of movement reports.
/// A pending request and a mesh with an incorrect index count differ.
fn check_levels(scene: &crate::scene::Scene, high: u32, frame: u64) {
    use crate::scene::GeomKey;
    let mut bound = [0; 4];
    let (mut pending, mut wrong) = (0, 0);
    for g in &scene.gpu {
        if let Some(GeomKey::Mesh {
            id: super::CROWD_DENSE_MESH,
            lod,
            ..
        }) = g.geom
        {
            bound[lod as usize] += 1;
            pending += usize::from(g.wanted_geom != g.geom);
            let indices = g.faces.iter().map(|f| f.cmd.index_count).sum::<u32>();
            wrong += usize::from(!g.rigged || indices != level_triangles(high, lod) * 3);
        }
    }
    log::info!("demo shirt levels: frame={frame} bound={bound:?} pending={pending} wrong={wrong}");
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Mix,
    Fixed(usize),
    Sparse,
}

pub(crate) fn mode() -> Option<Mode> {
    let value = std::env::var("AURORA_DEMO_CROWD_SKIN").ok()?;
    std::env::var_os("AURORA_DEMO_ANIMESH")?;
    super::crowd_worn()?;
    match value.trim() {
        "mix" => Some(Mode::Mix),
        "1" => Some(Mode::Fixed(1)),
        "2" => Some(Mode::Fixed(2)),
        "3" => Some(Mode::Fixed(3)),
        "4" => Some(Mode::Fixed(4)),
        "sparse" => Some(Mode::Sparse),
        _ => None,
    }
}

pub(crate) fn garment(rig: &Rig, triangles: u32, mode: Mode) -> (SkinInfo, Vec<FaceData>, Vec3, Vec3) {
    let bind = rig.world_with(&rig.local_rot, Vec3::ZERO, &rig.local_pos, &rig.scale);
    let names = [
        "mPelvis",
        "mTorso",
        "mChest",
        "mNeck",
        "mCollarLeft",
        "mShoulderLeft",
        "mElbowLeft",
        "mWristLeft",
        "mCollarRight",
        "mShoulderRight",
        "mElbowRight",
        "mWristRight",
    ];
    let worlds = names.map(|name| bind[rig.names[name]]);
    let origin = |i: usize| worlds[i].w_axis.truncate();
    let skin_info = SkinInfo {
        joint_names: names.map(str::to_owned).to_vec(),
        inverse_bind: worlds.iter().map(|m| m.inverse()).collect(),
        ..Default::default()
    };

    // One torso panel and two sleeves. With 250 rows and the UV seam
    // duplicated, the largest face has 50,451 vertices (u16 indices).
    let rows = triangles.div_ceil(800).clamp(8, 250);
    let mut faces = Vec::new();
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    let smooth = |a: f32, b: f32, t: f32| {
        let x = ((t - a) / (b - a)).clamp(0.0, 1.0);
        x * x * (3.0 - 2.0 * x)
    };
    for (start, side, sides) in [(0usize, 0.0f32, 200u32), (4, 1.0, 100), (8, -1.0, 100)] {
        let body = start == 0;
        let n = ((rows + 1) * (sides + 1)) as usize;
        let mut verts = Vec::with_capacity(n);
        let mut skin = Vec::with_capacity(n);
        let mut indices = Vec::with_capacity((rows * sides * 6) as usize);
        let point = |angle: f32, v: f32| {
            let (s, c) = angle.sin_cos();
            if body {
                let center = (origin(0) - 0.10 * Vec3::Z).lerp(origin(3), v);
                let waist = ((v - 0.31) * 5.0).powi(2);
                let fit = (1.0 - 0.17 * (-waist).exp() - 0.47 * smooth(0.84, 1.0, v)) * (1.0 + 0.018 * (14.0 * angle - 7.0 * v).cos());
                center + fit * Vec3::new(0.175 * c, 0.222 * s, 0.0)
            } else {
                let center = (origin(start + 1) - 0.042 * side * Vec3::Y).lerp(origin(start + 3), v);
                let r = (0.092 - 0.031 * v + 0.008 * smooth(0.90, 0.94, v)) * (1.0 + 0.026 * (8.0 * angle + 5.0 * v).sin());
                center + r * Vec3::new(c, 0.0, -side * s)
            }
        };
        for y in 0..=rows {
            let v = y as f32 / rows as f32;
            let (mut j, t) = if body && v < 0.34 {
                ([0, 1, 2, 3], smooth(0.13, 0.32, v))
            } else if body {
                ([1, 2, 0, 3], smooth(0.35, 0.81, v))
            } else {
                let b = start as u8;
                ([b + 1, b + 2, b, b + 3], smooth(0.43, 0.74, v))
            };
            // Put the dominant influence first. Transitions across the
            // elbow and spine carry more influences in the mixed case.
            if t > 0.5 {
                j.swap(0, 1);
            }
            let tail = t.min(1.0 - t);
            let count = match mode {
                Mode::Fixed(count) => count,
                Mode::Sparse => 2,
                _ if tail < 0.001 => 1,
                _ if tail < 0.15 => 2,
                _ => 4,
            };
            let mut weights = [0u16; 4];
            if count >= 2 {
                weights[1] = (65535.0 * tail.clamp(0.002, 0.47)).round() as u16;
            }
            if count >= 3 {
                weights[2] = 736;
            }
            if count == 4 {
                weights[3] = 391;
            }
            weights[0] = u16::MAX - weights[1] - weights[2] - weights[3];
            if mode == Mode::Sparse {
                j.swap(1, 3);
                weights.swap(1, 3);
            }
            for x in 0..=sides {
                let u = x as f32 / sides as f32;
                let a = if x == sides { 0.0 } else { std::f32::consts::TAU * u };
                let p = point(a, v);
                let du = point(a + 0.001, v) - point(a - 0.001, v);
                let dv = point(a, v + 0.001) - point(a, v - 0.001);
                let normal = du.cross(dv).normalize();
                let mut vertex = Vertex::new(p.to_array(), normal.to_array(), [u, v]);
                vertex.normal[3] = aurora_render::pack_tangent(vertex.normal, du.normalize().to_array(), 1.0);
                verts.push(vertex);
                skin.push(SkinVertex { joints: j, weights });
                lo = lo.min(p);
                hi = hi.max(p);
            }
        }
        for y in 0..rows {
            for x in 0..sides {
                let a = (y * (sides + 1) + x) as u16;
                let b = a + sides as u16 + 1;
                indices.extend([a, a + 1, b, a + 1, b + 1, b]);
            }
        }
        if jobs::legacy_triangle_order() {
            aurora_assets::legacy_triangle_order(&mut indices, verts.len());
        }
        faces.push(Some(FaceGeom {
            vertices: verts,
            indices,
            skin: Some(skin),
        }));
    }
    (skin_info, faces, lo, hi)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::avatar::AvatarLibrary;

    #[test]
    fn a_held_crowd_pose_samples_each_native_track_at_the_requested_time() {
        let clip = cannonball("30,1,160000,cannonball").unwrap();
        let held = cannonball("30,1,160000,panels, cannonball=0.73").unwrap();
        assert!(clip.looping && clip.joints.len() > 10);
        assert_eq!(held.joints.len(), clip.joints.len());
        for (pose, track) in held.joints.iter().zip(&clip.joints) {
            assert_eq!(pose.joint_name, track.joint_name);
            for time in [0., 0.73, clip.duration] {
                assert_eq!(pose.position_at(time), track.position_at(0.73));
                assert_eq!(pose.rotation_at(time), track.rotation_at(0.73));
            }
        }
        for invalid in ["30,1,160000", "1,cannonball=NaN", "1,cannonball=-1", "1,cannonball=60"] {
            assert!(cannonball(invalid).is_none());
        }
    }

    #[test]
    fn busy_props_never_replace_a_dancers_mesh() {
        use crate::demo::{CROWD_LIMIT, CROWD_WORN_START, CROWD_WORN_STRIDE, crowd_busy_events};
        let worn = CROWD_WORN_START..CROWD_WORN_START + CROWD_LIMIT * CROWD_WORN_STRIDE;
        let mut props = std::collections::HashSet::new();
        for event in crowd_busy_events(1) {
            if let aurora_net::NetEvent::ObjectUpdates { objects, .. } = event {
                for object in objects {
                    assert!(!worn.contains(&object.local_id));
                    assert!(props.insert(object.local_id));
                }
            }
        }
        assert!(!props.is_empty());
    }

    #[test]
    fn distance_changes_the_shirt_topology_and_preserves_its_skin() {
        let rig = Rig::new(&aurora_assets::Skeleton::parse(AvatarLibrary::skeleton_xml()).unwrap());
        let (reference, ..) = garment(&rig, 200_000, Mode::Mix);
        for (lod, expected) in [6400, 12800, 50400, 200_000].into_iter().enumerate() {
            let n = level_triangles(200_000, lod as u8);
            assert_eq!(n, expected);
            let (skin, faces, ..) = garment(&rig, n, Mode::Mix);
            assert_eq!(skin.joint_names, reference.joint_names);
            assert_eq!(skin.inverse_bind, reference.inverse_bind);
            assert_eq!(faces.iter().flatten().map(|f| f.indices.len() / 3).sum::<usize>(), n as usize);
        }
    }

    #[test]
    fn dense_shirt_preserves_its_seams_and_influence_counts() {
        let rig = Rig::new(&aurora_assets::Skeleton::parse(AvatarLibrary::skeleton_xml()).unwrap());
        for mode in [
            Mode::Mix,
            Mode::Fixed(1),
            Mode::Fixed(2),
            Mode::Fixed(3),
            Mode::Fixed(4),
            Mode::Sparse,
        ] {
            let triangles = if mode == Mode::Mix { 200_000 } else { 6_400 };
            let (skin, faces, lo, hi) = garment(&rig, triangles, mode);
            assert_eq!(faces.len(), 3);
            assert_eq!(skin.joint_names.len(), 12);
            assert_eq!(skin.inverse_bind.len(), 12);
            assert!(skin.alt_inverse_bind.is_empty());
            let mut counts = [0; 4];
            let mut total = 0;
            for (face, width) in faces.iter().zip([201, 101, 101]) {
                let face = face.as_ref().unwrap();
                total += face.indices.len() / 3;
                assert!(face.indices.iter().all(|&i| usize::from(i) < face.vertices.len()));
                for row in face.vertices.chunks_exact(width) {
                    assert_eq!(row[0].pos, row[width - 1].pos);
                    assert_eq!(row[0].normal, row[width - 1].normal);
                    assert_eq!([row[0].uv[0], row[width - 1].uv[0]], [0.0, 1.0]);
                }
                let stream = face.skin.as_ref().unwrap();
                assert_eq!(stream.len(), face.vertices.len());
                for (vertex, influence) in face.vertices.iter().zip(stream) {
                    let p = Vec3::from_array(vertex.pos);
                    assert!(p.cmpge(lo).all() && p.cmple(hi).all());
                    assert_ne!(vertex.normal[3], 0);
                    assert!(influence.joints.iter().all(|&j| j < 12));
                    assert_eq!(influence.weights.map(u32::from).iter().sum::<u32>(), 65535);
                    let active = influence.weights.map(|w| w > 0);
                    let n = active.into_iter().filter(|&x| x).count();
                    counts[n - 1] += 1;
                    match mode {
                        Mode::Fixed(k) => assert_eq!(n, k),
                        Mode::Sparse => assert_eq!(active, [true, false, false, true]),
                        Mode::Mix => {}
                    }
                }
            }
            assert_eq!(total, triangles as usize);
            if mode == Mode::Mix {
                assert_eq!(counts, [54_446, 21_944, 0, 24_763]);
            }
        }
    }
}
