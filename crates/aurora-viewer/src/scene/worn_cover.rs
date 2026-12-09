//! What the outfits of avatars hide of what they wear, measured on request
//! from the test bar of the levels of detail (app/lod_repair_bar.rs,
//! `AURORA_LOD_REPAIR_BAR`): the rigged meshes of the nearest avatars are
//! posed on the processor as their skeletons pose them now, and
//! `mesh_lod::cover` counts their triangles no eye outside reaches (a body
//! under opaque clothes). Nothing is drawn differently: it tells what
//! leaving these triangles out would save, before anything is built for
//! it.
//!
//! It reads the high level as uploaded, face by face as drawn now: a face
//! left out for its transparency is neither counted nor a cover, a blended
//! or masked face is counted and covers nothing. What is not rigged (an
//! object on an attachment point) and the system body neither cover nor
//! count.

use super::meshes::MeshView;
use super::{GeomKey, Pass, Scene};
use crate::world::World;
use aurora_assets::mesh_lod::cover::{self, Hidden, Part};
use aurora_assets::{MeshFace, SkinInfo};
use glam::{Mat4, Vec3};
use std::sync::mpsc;
use std::time::Instant;

/// Avatars measured at once, the nearest to the camera first, and how far
/// from it they are looked for, in metres.
pub const AVATARS: usize = 6;
pub const REACH: f32 = 30.0;
/// Attachments named in the log for each avatar: those that hide the most.
const NAMED: usize = 12;

/// A rigged mesh an avatar wears, as drawn now.
struct Worn {
    mesh: MeshView,
    /// Its faces drawn: texture-entry index, opaque, two-sided.
    faces: Vec<(usize, bool, bool)>,
    /// Its attachment, in `Wearer::attachments`.
    attachment: usize,
}

struct Wearer {
    distance: f32,
    /// The matrices of its skeleton now.
    palette: Vec<Mat4>,
    worn: Vec<Worn>,
    attachments: Vec<String>,
    /// Rigged meshes it wears that could not be read (still loading).
    left_out: u32,
}

/// What one attachment keeps out of every eye's reach.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AttachmentCover {
    pub name: String,
    pub cover: Hidden,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AvatarCover {
    pub distance: f32,
    /// Rigged meshes measured, and those left out (not loaded yet, or
    /// without a readable high level).
    pub meshes: u32,
    pub left_out: u32,
    pub cover: Hidden,
    /// By what they hide, the most first.
    pub attachments: Vec<AttachmentCover>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub avatars: Vec<AvatarCover>,
    pub seconds: f32,
}

impl Report {
    pub fn total(&self) -> Hidden {
        let mut total = Hidden::default();
        for a in &self.avatars {
            total.add(&a.cover);
        }
        total
    }

    /// The measure in the log, an avatar a line and its attachments below.
    pub fn log(&self) {
        let counts = |h: &Hidden| {
            let share = |n: u32| 100.0 * n as f32 / h.triangles.max(1) as f32;
            format!(
                "{} triangles, out of every eye's reach: {} ({:.1} %) more than 1 mm under their cover, {} ({:.1} %) more than 5 mm, {} ({:.1} %) more than 20 mm",
                h.triangles,
                h.hidden[0],
                share(h.hidden[0]),
                h.hidden[1],
                share(h.hidden[1]),
                h.hidden[2],
                share(h.hidden[2])
            )
        };
        for (i, a) in self.avatars.iter().enumerate() {
            log::info!(
                "worn cover: avatar {} of {}, {:.1} m away, {} rigged meshes ({} left out): {}",
                i + 1,
                self.avatars.len(),
                a.distance,
                a.meshes,
                a.left_out,
                counts(&a.cover)
            );
            for part in a.attachments.iter().take(NAMED) {
                log::info!("worn cover:   '{}': {}", part.name, counts(&part.cover));
            }
        }
        log::info!(
            "worn cover: {} avatars in {:.1} s ({} views of {} pixels a side, high levels as uploaded): {}",
            self.avatars.len(),
            self.seconds,
            cover::VIEWS,
            cover::SIZE,
            counts(&self.total())
        );
    }
}

/// A measure under way on its own thread.
pub struct Measure {
    rx: mpsc::Receiver<Report>,
    pub avatars: usize,
}

impl Measure {
    /// Its report once it has one: `Some(None)` when its thread ended
    /// without one.
    pub fn poll(&self) -> Option<Option<Report>> {
        match self.rx.try_recv() {
            Ok(report) => Some(Some(report)),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(None),
        }
    }
}

/// The matrix of each joint of a mesh: its bind shape and inverse bind,
/// then the skeleton's joint as posed, as the vertex shader composes them
/// (`skin_matrix` in object.wgsl, the bindings of `SkinBinds::mesh`).
pub(super) fn joint_matrices(skin: &SkinInfo, rig: &super::anim::Rig, palette: &[Mat4]) -> Vec<Mat4> {
    skin.joint_names
        .iter()
        .zip(&skin.inverse_bind)
        .map(|(name, inverse_bind)| {
            let (joint, inverse_bind) = rig.skin_bind(name, *inverse_bind);
            palette.get(joint).copied().unwrap_or(Mat4::IDENTITY) * inverse_bind * skin.bind_shape
        })
        .collect()
}

/// The vertices of a face where its joints put them; None for a face
/// without weights.
pub(super) fn posed(face: &MeshFace, joints: &[Mat4]) -> Option<Vec<Vec3>> {
    if face.joints.len() != face.positions.len() || face.weights.len() != face.positions.len() {
        return None;
    }
    let at = |j: u8| joints.get(j as usize).copied().unwrap_or(Mat4::IDENTITY);
    Some(
        face.positions
            .iter()
            .zip(face.joints.iter().zip(&face.weights))
            .map(|(p, (j, w))| {
                let p = Vec3::from_array(*p);
                let mut sum = Vec3::ZERO;
                let mut weight = 0.0;
                for k in 0..4 {
                    if w[k] > 0.0 {
                        sum += at(j[k]).transform_point3(p) * w[k];
                        weight += w[k];
                    }
                }
                if weight > 1e-4 {
                    sum / weight
                } else {
                    at(j[0]).transform_point3(p)
                }
            })
            .collect(),
    )
}

/// The faces of a wearer's meshes as posed, each with its attachment, and
/// the meshes that could not be read.
fn parts(wearer: &Wearer, rig: &super::anim::Rig) -> (Vec<Part>, Vec<usize>, u32) {
    let (mut parts, mut owners, mut left_out) = (Vec::new(), Vec::new(), wearer.left_out);
    for worn in &wearer.worn {
        let faces = worn
            .mesh
            .lod_section(3)
            .and_then(|section| aurora_assets::decode_mesh_lod(section).ok());
        let (Some(faces), Some(skin)) = (faces, worn.mesh.skin.as_deref()) else {
            left_out += 1;
            continue;
        };
        let joints = joint_matrices(skin, rig, &wearer.palette);
        let before = parts.len();
        for &(fi, opaque, two_sided) in &worn.faces {
            let Some(face) = faces.get(fi).filter(|f| !f.is_empty()) else {
                continue;
            };
            let Some(positions) = posed(face, &joints) else {
                continue;
            };
            parts.push(Part {
                positions,
                indices: face.indices.iter().map(|&i| u32::from(i)).collect(),
                opaque,
                two_sided,
            });
            owners.push(worn.attachment);
        }
        if parts.len() == before {
            left_out += 1;
        }
    }
    (parts, owners, left_out)
}

fn measure(wearers: &[Wearer], rig: &super::anim::Rig) -> Report {
    let start = Instant::now();
    let avatars = wearers
        .iter()
        .map(|wearer| {
            let (parts, owners, left_out) = parts(wearer, rig);
            let found = cover::hidden(&parts, cover::VIEWS, cover::SIZE);
            let mut attachments: Vec<AttachmentCover> = wearer
                .attachments
                .iter()
                .map(|name| AttachmentCover {
                    name: name.clone(),
                    cover: Hidden::default(),
                })
                .collect();
            let mut total = Hidden::default();
            for (h, &owner) in found.iter().zip(&owners) {
                total.add(h);
                if let Some(a) = attachments.get_mut(owner) {
                    a.cover.add(h);
                }
            }
            attachments.retain(|a| a.cover.triangles > 0);
            attachments.sort_by(|a, b| {
                b.cover.hidden[0]
                    .cmp(&a.cover.hidden[0])
                    .then(b.cover.triangles.cmp(&a.cover.triangles))
            });
            AvatarCover {
                distance: wearer.distance,
                meshes: (wearer.worn.len() as u32 + wearer.left_out).saturating_sub(left_out),
                left_out,
                cover: total,
                attachments,
            }
        })
        .collect();
    Report {
        avatars,
        seconds: start.elapsed().as_secs_f32(),
    }
}

/// The root of the attachment object `idx` belongs to: the last object
/// before the avatar.
pub(super) fn attachment_root(world: &World, mut idx: usize) -> usize {
    for _ in 0..super::sync_sets::MAX_DEPTH {
        let Some(parent) = world.objects.get(idx).and_then(|o| world.objects.parent_of(o)) else {
            break;
        };
        if world.objects.get(parent).is_none_or(|p| p.is_avatar()) {
            break;
        }
        idx = parent;
    }
    idx
}

/// How the log names an attachment: the inventory item of one of ours,
/// else its attachment point (the names of the others' are not known
/// without asking the region for them).
pub(super) fn attachment_name(world: &World, root: usize) -> String {
    let Some(o) = world.objects.get(root) else {
        return "?".to_owned();
    };
    o.attachment_item_id()
        .and_then(|id| world.inventory.items.get(&id))
        .map(|item| item.name.clone())
        .unwrap_or_else(|| format!("attachment point {}", o.attachment_point()))
}

impl Scene {
    /// The matrices of the skeleton of the avatar `avatar` as posed now;
    /// None when it has none.
    pub(super) fn skeleton_now(&self, world: &World, avatar: usize) -> Option<Vec<Mat4>> {
        let id = world.objects.get(avatar)?.full_id;
        let base = self.palette_of(&id)? as usize;
        let palette = self.palettes.get(base..base + super::anim::PALETTE_JOINTS)?;
        Some(palette.iter().map(Mat4::from_cols_array_2d).collect())
    }

    /// The avatar `avatar`, `distance` from the camera, with the rigged
    /// meshes it wears as they are drawn now; None when it wears none.
    fn wearer(&self, world: &World, avatar: usize, distance: f32) -> Option<Wearer> {
        let palette = self.skeleton_now(world, avatar)?;
        let (mut roots, mut attachments, mut worn, mut left_out) = (Vec::new(), Vec::new(), Vec::new(), 0);
        for (idx, g) in self.gpu.iter().enumerate() {
            if g.owner_avatar != Some(avatar) || !g.rigged || g.hud || g.is_avatar {
                continue;
            }
            let faces: Vec<(usize, bool, bool)> = g
                .faces
                .iter()
                .filter(|f| f.pass != Pass::Hidden)
                .map(|f| {
                    let opaque = matches!(f.pass, Pass::Opaque | Pass::OpaqueTwoSided);
                    let two_sided = f.two_sided || matches!(f.pass, Pass::OpaqueTwoSided | Pass::MaskTwoSided);
                    (f.te_index as usize, opaque, two_sided)
                })
                .collect();
            if faces.is_empty() {
                // (nothing of it is drawn: nothing to count)
                continue;
            }
            let view = match g.geom {
                Some(GeomKey::Mesh { id, .. }) => self.meshes.view(&id),
                _ => None,
            };
            // (a face whose texture has not come counts as opaque until
            // then: not read before it is known)
            let Some(mesh) = view.filter(|v| g.tex_known && v.skin.as_ref().is_some_and(|s| !s.joint_names.is_empty())) else {
                left_out += 1;
                continue;
            };
            let root = attachment_root(world, idx);
            let attachment = roots.iter().position(|r| *r == root).unwrap_or_else(|| {
                roots.push(root);
                attachments.push(attachment_name(world, root));
                roots.len() - 1
            });
            worn.push(Worn { mesh, faces, attachment });
        }
        (!worn.is_empty()).then_some(Wearer {
            distance,
            palette,
            worn,
            attachments,
            left_out,
        })
    }

    /// Starts measuring what the outfits of the avatars nearest to `eye`
    /// hide ([`AVATARS`] at most, within [`REACH`]), on a thread of its
    /// own: None when none of them wears a rigged mesh.
    pub fn measure_worn_cover(&self, world: &World, eye: Vec3) -> Option<Measure> {
        let mut near: Vec<(f32, usize)> = self
            .gpu
            .iter()
            .enumerate()
            .filter(|(_, g)| g.is_avatar)
            .map(|(idx, g)| (g.center.distance(eye), idx))
            .filter(|(distance, _)| *distance <= REACH)
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        let wearers: Vec<Wearer> = near
            .into_iter()
            .filter_map(|(distance, avatar)| self.wearer(world, avatar, distance))
            .take(AVATARS)
            .collect();
        if wearers.is_empty() {
            return None;
        }
        let avatars = wearers.len();
        let rig = self.avatar_lib.rig.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("worn-cover".to_owned())
            .spawn(move || {
                let _ = tx.send(measure(&wearers, &rig));
            })
            .ok()?;
        Some(Measure { rx, avatars })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vertex_goes_where_its_joints_put_it_by_their_weights() {
        let face = MeshFace {
            positions: vec![[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            indices: vec![0, 1, 2],
            joints: vec![[0, 0, 0, 0], [0, 1, 0, 0], [9, 1, 0, 0]],
            weights: vec![[1.0, 0.0, 0.0, 0.0], [0.5, 0.5, 0.0, 0.0], [0.0, 0.0, 0.0, 0.0]],
            ..Default::default()
        };
        let joints = [
            Mat4::from_translation(Vec3::new(0.0, 0.0, 2.0)),
            Mat4::from_translation(Vec3::new(4.0, 0.0, 0.0)),
        ];
        let at = posed(&face, &joints).expect("weighted");
        assert_eq!(at[0], Vec3::new(1.0, 0.0, 2.0));
        assert_eq!(at[1], Vec3::new(2.0, 1.0, 1.0));
        // without a weight, its first joint; a joint the mesh does not
        // have leaves it where it is
        assert_eq!(at[2], Vec3::new(0.0, 0.0, 1.0));
        let unweighted = MeshFace {
            joints: Vec::new(),
            weights: Vec::new(),
            ..face
        };
        assert!(posed(&unweighted, &joints).is_none());
    }

    #[test]
    fn a_report_adds_its_avatars_up() {
        let avatar = |triangles, hidden| AvatarCover {
            cover: Hidden { triangles, hidden },
            ..Default::default()
        };
        let report = Report {
            avatars: vec![avatar(100, [40, 30, 10]), avatar(50, [5, 0, 0])],
            seconds: 1.0,
        };
        assert_eq!(
            report.total(),
            Hidden {
                triangles: 150,
                hidden: [45, 30, 10]
            }
        );
        assert_eq!(Report::default().total(), Hidden::default());
    }
}
