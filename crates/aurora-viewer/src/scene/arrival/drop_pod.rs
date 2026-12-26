//! The drawer of the drop pod (`crate::arrival::drop_pod`): drawn in the
//! world for this viewer only, like the easter egg's cat
//! (`scene/spinning_cat.rs`). Nothing of it reaches the grid, and it is no object
//! of the world: it cannot be selected, touched or seen by anyone else.
//!
//! The pod is made here, from flat faces (no model, no texture): a
//! hexagonal capsule on a heat shield, a tapered shoulder with a beacon, a
//! band of light, and a door on the face toward the camera that swings
//! down into a ramp. Its floor is the landing point: the heat shield is
//! driven into the ground. Its meshes go to the GPU the first time a pod
//! falls and stay until the scene is cleared; with the effect off nothing
//! of it is made.
//!
//! The trail and the impact's dust are billboards of the frame's particle
//! list, worked out from the time alone (no emitter, no state).

use crate::arrival::Show;
use crate::arrival::drop_pod::{self as pod, Frame, POD_HEIGHT, POD_RADIUS};
use aurora_render::{DrawCmd, DrawLists, DrawRecord, MeshAlloc, ParticleInstance, Renderer, ShadowCaster, Vertex, flags, particle_flags};
use glam::{Mat4, Quat, Vec3};

/// Heights of the shape (m, from the floor): the heat shield under it, the
/// body, the shoulder and its beacon.
const SHIELD_DEPTH: f32 = 0.35;
const SHIELD_RADIUS: f32 = 0.55;
const BODY_TOP: f32 = 2.2;
const SHOULDER_RADIUS: f32 = 0.45;
const BEACON_RADIUS: f32 = 0.1;
const BEACON_TOP: f32 = POD_HEIGHT + 0.18;
/// The band of light around the body, and how far it stands out.
const BAND: (f32, f32) = (1.9, 2.0);
const BAND_OUT: f32 = 0.012;
const DOOR_THICKNESS: f32 = 0.05;
/// Reach of the pod from its centre, door open (for its bounds).
const REACH: f32 = 2.6;

/// Colours (linear): a pale shell, a dark shield; the band and the beacon
/// take the theme's accent (`Palette::violet`), the shield's heat an ember
/// orange.
const SHELL: [f32; 3] = [0.62, 0.64, 0.68];
const SHIELD: [f32; 3] = [0.08, 0.08, 0.09];
const HEAT: [f32; 3] = [4.0, 1.3, 0.25];

/// The parts of the pod, one mesh and one record each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Shell,
    Shield,
    Lights,
    Door,
}
const PARTS: [Part; 4] = [Part::Shell, Part::Shield, Part::Lights, Part::Door];

/// Flat-shaded faces into vertices and indices.
#[derive(Default)]
struct Builder {
    vertices: Vec<Vertex>,
    indices: Vec<u16>,
}

impl Builder {
    /// A flat polygon, its corners counter-clockwise seen from outside.
    fn face(&mut self, corners: &[Vec3]) {
        let n = (corners[1] - corners[0]).cross(corners[2] - corners[0]).normalize_or(Vec3::Z);
        let base = self.vertices.len() as u16;
        for (i, c) in corners.iter().enumerate() {
            let u = i as f32 / corners.len() as f32;
            self.vertices.push(Vertex::new(c.to_array(), n.to_array(), [u, c.z / BEACON_TOP]));
        }
        for i in 1..corners.len() as u16 - 1 {
            self.indices.extend([base, base + i, base + i + 1]);
        }
    }

    /// The sides of a hexagonal frustum from `(z0, r0)` up to `(z1, r1)`,
    /// leaving out the sides `skip` says.
    fn ring(&mut self, (z0, r0): (f32, f32), (z1, r1): (f32, f32), skip: impl Fn(usize) -> bool) {
        for i in (0..6).filter(|&i| !skip(i)) {
            let (a, b) = (corner(i, r0, z0), corner(i + 1, r0, z0));
            let (c, d) = (corner(i + 1, r1, z1), corner(i, r1, z1));
            self.face(&[a, b, c, d]);
        }
    }

    /// A flat hexagon at `z`, facing up or down.
    fn cap(&mut self, z: f32, r: f32, up: bool) {
        let mut corners: Vec<Vec3> = (0..6).map(|i| corner(i, r, z)).collect();
        if !up {
            corners.reverse();
        }
        self.face(&corners);
    }
}

/// Corner `i` of the hexagon of radius `r` at height `z`: the corners stand
/// at ±30° around +X, so side 0 faces +X (the door's).
fn corner(i: usize, r: f32, z: f32) -> Vec3 {
    let a = (-30.0 + 60.0 * i as f32).to_radians();
    Vec3::new(a.cos() * r, a.sin() * r, z)
}

/// The distance from the axis to the middle of a side.
fn apothem(r: f32) -> f32 {
    r * 30f32.to_radians().cos()
}

/// The mesh of each part, the pod standing on its floor at the origin, its
/// door toward +X.
fn mesh(part: Part) -> (Vec<Vertex>, Vec<u16>) {
    let mut b = Builder::default();
    let r = POD_RADIUS;
    match part {
        Part::Shell => {
            // the body, open where the door stands, and its shoulder
            b.ring((0.0, r), (BODY_TOP, r), |i| i == 0);
            b.ring((BODY_TOP, r), (POD_HEIGHT, SHOULDER_RADIUS), |_| false);
            b.cap(POD_HEIGHT, SHOULDER_RADIUS, true);
            // the floor inside
            b.cap(0.0, r, true);
        }
        Part::Shield => {
            b.ring((-SHIELD_DEPTH, SHIELD_RADIUS), (0.0, r), |_| false);
            b.cap(-SHIELD_DEPTH, SHIELD_RADIUS, false);
        }
        Part::Lights => {
            let (lo, hi) = BAND;
            let out = r + BAND_OUT / apothem(1.0);
            b.ring((lo, out), (hi, out), |i| i == 0);
            b.ring((POD_HEIGHT, BEACON_RADIUS), (BEACON_TOP, BEACON_RADIUS), |_| false);
            b.cap(BEACON_TOP, BEACON_RADIUS, true);
        }
        Part::Door => {
            // a slab filling side 0, its hinge along the floor's edge; the
            // light strip across it is part of the band (lights)
            let (a, c) = (corner(0, r, 0.0), corner(1, r, 0.0));
            let (top_a, top_c) = (corner(0, r, BODY_TOP), corner(1, r, BODY_TOP));
            let t = Vec3::X * DOOR_THICKNESS;
            b.face(&[a, c, top_c, top_a]);
            b.face(&[c - t, a - t, top_a - t, top_c - t]);
            b.face(&[top_a - t, top_a, top_c, top_c - t]);
            b.face(&[a - t, c - t, c, a]);
            b.face(&[a - t, a, top_a, top_a - t]);
            b.face(&[c, c - t, top_c - t, top_c]);
        }
    }
    (b.vertices, b.indices)
}

/// The hinge's place in the pod (the floor's edge on the door's side).
fn hinge() -> Vec3 {
    Vec3::X * apothem(POD_RADIUS)
}

enum State {
    Idle,
    Ready(Vec<MeshAlloc>),
    /// No room on the GPU: no pod until the scene is cleared.
    Failed,
}

pub struct DropPod {
    state: State,
    records: Vec<u32>,
    cmds: Vec<(DrawCmd, Vec3, bool)>,
}

impl Default for DropPod {
    fn default() -> Self {
        DropPod {
            state: State::Idle,
            records: Vec::new(),
            cmds: Vec::new(),
        }
    }
}

/// The pod's frame in `show`, if the pod plays.
fn pod_frame(show: Option<&Show>) -> Option<&Frame> {
    match show {
        Some(Show::DropPod(f)) => Some(f),
        _ => None,
    }
}

impl super::Drawer for DropPod {
    fn draws(&self, show: &Show) -> bool {
        pod_frame(Some(show)).is_some()
    }

    fn clear(&mut self, renderer: &mut Renderer) {
        DropPod::clear(self, renderer);
    }

    fn update(&mut self, renderer: &mut Renderer, show: Option<&Show>, accent: [f32; 3]) {
        DropPod::update(self, renderer, pod_frame(show), accent);
    }

    fn append(&self, lists: &mut DrawLists) {
        DropPod::append(self, lists);
    }

    fn particles(&self, out: &mut Vec<ParticleInstance>, show: &Show, accent: [u8; 3], limit: usize) {
        if let Some(f) = pod_frame(Some(show)) {
            particles(out, f, accent, limit);
        }
    }
}

impl DropPod {
    /// Frees everything (the scene is cleared).
    pub fn clear(&mut self, renderer: &mut Renderer) {
        for record in self.records.drain(..) {
            renderer.records.free(record);
        }
        if let State::Ready(meshes) = std::mem::replace(&mut self.state, State::Idle) {
            for mesh in meshes {
                renderer.free_mesh(mesh);
            }
        }
        self.cmds.clear();
    }

    /// The draws of this frame; `None`: no pod (its meshes stay for the
    /// next one). `accent`: the theme's (linear), for the band and the
    /// beacon.
    pub fn update(&mut self, renderer: &mut Renderer, frame: Option<&Frame>, accent: [f32; 3]) {
        self.cmds.clear();
        let Some(frame) = frame else {
            return;
        };
        if matches!(self.state, State::Idle) {
            self.state = Self::upload(renderer);
        }
        let State::Ready(meshes) = &self.state else {
            return;
        };
        let pose = &frame.pose;
        let body = Mat4::from_rotation_translation(pose.rotation, frame.landing + pose.offset);
        let swing = Quat::from_rotation_y(pod::DOOR_OPEN * pose.door);
        let door = body * Mat4::from_translation(hinge()) * Mat4::from_quat(swing) * Mat4::from_translation(-hinge());
        let centre = frame.landing + pose.offset + Vec3::Z * (POD_HEIGHT * 0.5);
        for (index, (part, mesh)) in PARTS.iter().zip(meshes).enumerate() {
            // (the emissive's w: how much of it goes to the glow pass)
            let heat = pose.heat * pose.heat;
            let (color, emissive, glow, metal, rough) = match part {
                Part::Shell | Part::Door => (SHELL, [0.0; 3], 0.0, 0.7, 0.35),
                Part::Shield => (SHIELD, HEAT.map(|c| c * heat), heat, 0.2, 0.8),
                Part::Lights => (accent, accent.map(|c| c * 2.5), 1.0, 0.0, 0.5),
            };
            let record = DrawRecord {
                model: if *part == Part::Door { door } else { body }.to_cols_array_2d(),
                base_color: [color[0], color[1], color[2], 1.0],
                emissive: [emissive[0], emissive[1], emissive[2], glow],
                params: [0.0, metal, rough, 0.5],
                tex: [
                    aurora_render::textures::WHITE,
                    aurora_render::textures::FLAT_NORMAL,
                    aurora_render::textures::WHITE,
                    aurora_render::textures::WHITE,
                ],
                spec_color: [1.0, 1.0, 0.0, 0.0],
                flags: [flags::PBR | flags::DOUBLE_SIDED, 0, 0, 0],
                ..Default::default()
            };
            let slot = match self.records.get(index) {
                Some(&slot) => {
                    renderer.records.set(slot, record);
                    slot
                }
                None => {
                    let slot = renderer.records.alloc(record);
                    self.records.push(slot);
                    slot
                }
            };
            let cmd = DrawCmd {
                index_count: mesh.index_count,
                first_index: mesh.index_offset,
                base_vertex: mesh.vertex_offset as i32,
                record: slot,
                bounds: [0.0; 4],
            }
            .with_bounds(centre, REACH);
            self.cmds.push((cmd, centre, glow > 0.05));
        }
    }

    fn upload(renderer: &mut Renderer) -> State {
        let mut meshes = Vec::new();
        for part in PARTS {
            let (vertices, indices) = mesh(part);
            match renderer.upload_mesh(&vertices, &indices) {
                Some(mesh) => meshes.push(mesh),
                None => {
                    log::warn!("drop pod: no room for its meshes");
                    for mesh in meshes {
                        renderer.free_mesh(mesh);
                    }
                    return State::Failed;
                }
            }
        }
        State::Ready(meshes)
    }

    /// Adds the pod to the frame's lists, once the world's are built.
    pub fn append(&self, lists: &mut DrawLists) {
        for (cmd, center, glow) in &self.cmds {
            lists.opaque_two_sided.push(*cmd);
            lists.shadow_casters.push(ShadowCaster {
                cmd: *cmd,
                center: *center,
                radius: REACH,
                alpha: false,
                two_sided: true,
            });
            if *glow {
                lists.glow.push(*cmd);
            }
        }
    }
}

/// A repeatable random number in 0–1 for particle `i` and `channel`.
fn random(i: u32, channel: u32) -> f32 {
    let mut v = i.wrapping_mul(747_796_405).wrapping_add(channel.wrapping_mul(2_891_336_453));
    v = ((v >> ((v >> 28) + 4)) ^ v).wrapping_mul(277_803_737);
    ((v ^ (v >> 22)) & 65535) as f32 / 65535.0
}

/// The trail and the dust of the pod `t` s after it started, at most
/// `limit` of them (the particle setting's share). Worked out from the time
/// alone: nothing is kept from one frame to the next.
pub fn particles(out: &mut Vec<ParticleInstance>, frame: &Frame, accent: [u8; 3], limit: usize) {
    let (landing, from, pose) = (frame.landing, frame.from, &frame.pose);
    let limit = limit.min(160);
    let start = out.len();
    if limit == 0 {
        return;
    }
    // ---- the trail: a glowing line along the path above the pod, its
    // older part thinner and fainter, and sparks shed along it
    if pose.trail > 0.0 {
        let top = landing + pose.offset + Vec3::Z * POD_HEIGHT;
        let up = (Vec3::Z + from * pod::SLANT).normalize();
        let length = 18.0;
        let segments = (limit as u32).min(12);
        for s in 0..segments {
            let a = s as f32 / segments as f32;
            let b = (s + 1) as f32 / segments as f32;
            let p0 = top + up * (length * a * a);
            let p1 = top + up * (length * b * b);
            let fade = (1.0 - a) * pose.trail;
            out.push(ParticleInstance {
                pos: ((p0 + p1) * 0.5).to_array(),
                size: [0.9 * (1.0 - a) + 0.15, (p1 - p0).length()],
                flags: particle_flags::EMISSIVE | particle_flags::ADDITIVE | particle_flags::AXIS | particle_flags::LINE,
                color: [255, (200.0 - 90.0 * a) as u8, (130.0 - 100.0 * a) as u8, (fade * 255.0) as u8],
                // (the whole segment, a little longer so that neighbours
                // meet: the shader takes its length from the axis)
                axis: ((p1 - p0) * 1.03).to_array(),
                glow: fade * 1.5,
                ..Default::default()
            });
        }
        for i in 0..(limit as u32 / 4).min(24) {
            let along = random(i, 1) * length * 0.6;
            let side = Vec3::new(random(i, 2) - 0.5, random(i, 3) - 0.5, 0.0) * 0.8;
            let fade = (1.0 - along / (length * 0.6)) * pose.trail;
            out.push(ParticleInstance {
                pos: (top + up * along + side).to_array(),
                size: [0.06 + 0.06 * random(i, 4); 2],
                flags: particle_flags::EMISSIVE | particle_flags::ADDITIVE,
                color: [accent[0].max(200), accent[1], accent[2], (fade * 200.0) as u8],
                glow: fade * 0.6,
                ..Default::default()
            });
        }
    }
    // ---- the dust: a ring rolling out from the impact, rising and fading
    let Some(age) = pose.since_impact.filter(|a| (0.0..1.6).contains(a)) else {
        return;
    };
    for i in 0..limit.saturating_sub(out.len() - start).min(120) as u32 {
        let life = 0.9 + random(i, 5) * 0.7;
        let fade = (1.0 - age / life).max(0.0);
        if fade <= 0.0 {
            continue;
        }
        let angle = random(i, 6) * std::f32::consts::TAU;
        let speed = 2.5 + random(i, 7) * 3.5;
        // fast at first, slowed by the air
        let out_by = POD_RADIUS * 0.8 + speed * (1.0 - (-age * 3.0).exp()) / 3.0;
        let rise = 0.1 + age * (0.4 + random(i, 8) * 0.6);
        let position = landing + Vec3::new(angle.cos() * out_by, angle.sin() * out_by, rise);
        let size = 0.25 + random(i, 9) * 0.3 + age * 0.9;
        let shade = (150.0 + random(i, 10) * 40.0) as u8;
        out.push(ParticleInstance {
            pos: position.to_array(),
            size: [size; 2],
            flags: 0,
            color: [
                shade,
                (f32::from(shade) * 0.92) as u8,
                (f32::from(shade) * 0.82) as u8,
                (fade * fade * 150.0) as u8,
            ],
            ..Default::default()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds(vertices: &[Vertex]) -> (Vec3, Vec3) {
        vertices.iter().fold((Vec3::MAX, Vec3::MIN), |(lo, hi), v| {
            let p = Vec3::from_array(v.pos);
            (lo.min(p), hi.max(p))
        })
    }

    #[test]
    fn every_part_is_whole_triangles_within_its_vertices() {
        for part in PARTS {
            let (vertices, indices) = mesh(part);
            assert!(!vertices.is_empty() && indices.len().is_multiple_of(3), "{part:?}");
            assert!(indices.iter().all(|&i| usize::from(i) < vertices.len()), "{part:?}");
        }
    }

    #[test]
    fn the_pod_stands_on_its_floor_with_room_for_an_avatar() {
        let (lo, hi) = bounds(&mesh(Part::Shell).0);
        assert!(lo.z.abs() < 1e-5 && (hi.z - POD_HEIGHT).abs() < 1e-5, "{lo} {hi}");
        // room inside for an avatar's shoulders, the shield under the floor
        assert!(apothem(POD_RADIUS) > 0.6);
        let (lo, hi) = bounds(&mesh(Part::Shield).0);
        assert!((lo.z + SHIELD_DEPTH).abs() < 1e-5 && hi.z.abs() < 1e-5);
        // the beacon on top
        let (_, hi) = bounds(&mesh(Part::Lights).0);
        assert!((hi.z - BEACON_TOP).abs() < 1e-5);
    }

    #[test]
    fn the_door_fills_the_gap_on_the_x_side_and_opens_flat_on_the_ground() {
        let (vertices, _) = mesh(Part::Door);
        let (lo, hi) = bounds(&vertices);
        assert!((hi.x - apothem(POD_RADIUS)).abs() < 1e-4 && lo.x < hi.x);
        assert!(
            (hi.y - lo.y - POD_RADIUS).abs() < 1e-4,
            "a side of the hexagon is as long as its radius"
        );
        // open: turned about its hinge, the door lies on the ground outside
        let swing =
            Mat4::from_translation(hinge()) * Mat4::from_quat(Quat::from_rotation_y(pod::DOOR_OPEN)) * Mat4::from_translation(-hinge());
        let moved: Vec<Vec3> = vertices.iter().map(|v| swing.transform_point3(Vec3::from_array(v.pos))).collect();
        assert!(moved.iter().all(|p| p.z > -1e-3 && p.z < DOOR_THICKNESS + 1e-3), "flat");
        assert!(moved.iter().all(|p| p.x >= hinge().x - 1e-3), "outside the pod");
    }

    #[test]
    fn the_hexagon_has_a_side_facing_the_door() {
        let (a, b) = (corner(0, 1.0, 0.0), corner(1, 1.0, 0.0));
        assert!((a.x - b.x).abs() < 1e-6 && a.x > 0.0 && (a.y + b.y).abs() < 1e-6);
    }

    #[test]
    fn particles_stay_within_their_share_and_stop_after_the_dust() {
        let from = Vec3::X;
        let mut out = Vec::new();
        let at = |t: f32| Frame {
            landing: Vec3::ZERO,
            from,
            pose: pod::pose(t, from, 0.0),
        };
        let falling = at(0.5);
        particles(&mut out, &falling, [120, 80, 255], 160);
        assert!(!out.is_empty() && out.len() <= 160);
        out.clear();
        let landed = at(pod::FALL + 0.1);
        particles(&mut out, &landed, [120, 80, 255], 60);
        assert!(!out.is_empty() && out.len() <= 60);
        out.clear();
        particles(&mut out, &landed, [120, 80, 255], 0);
        assert!(out.is_empty(), "no particles allowed");
        let late = at(pod::TOTAL - 0.1);
        particles(&mut out, &late, [120, 80, 255], 160);
        assert!(out.is_empty(), "the dust settled");
    }
}
