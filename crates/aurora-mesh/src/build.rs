//! One face of a mesh, from its decoded streams to what the GPU draws: vertices with their tangents, skin records, triangles in the order
//! the reference viewers draw them.

use crate::MeshFace;
use crate::skin_records::{JointMap, Rigging, records};
use crate::vertex::{SkinVertex, Vertex};
use crate::vertices::{Bind, vertices_into};
use crate::{order, tangents};
use glam::{Mat4, Vec3};

/// What the GPU draws of a face.
#[derive(Clone, Debug, Default)]
pub struct Geometry {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u16>,
    /// One record per vertex when the mesh has a joint map.
    pub skin: Option<Vec<SkinVertex>>,
}

/// What all the faces of a mesh share, prepared once.
#[derive(Clone, Default)]
pub struct Shared {
    bind: Option<Bind>,
    joints: Option<JointMap>,
}

impl Shared {
    pub fn matrix(&self) -> Option<Mat4> {
        self.bind.as_ref().map(Bind::matrix)
    }

    /// Keep a temporary base vector for sequential faces. A welded face has
    /// its own final vector, so this one can be reused straight away.
    pub fn vertices_into(&self, face: &MeshFace, bounds: &mut Bounds, out: &mut Vec<Vertex>) -> bool {
        vertices_into(face, self.bind.as_ref(), &mut bounds.min, &mut bounds.max, out)
    }

    /// Map only the final vertices, in the order of the splits at tangent seams.
    pub fn skin(&self, face: &MeshFace, sources: Option<&[u16]>) -> Option<Vec<SkinVertex>> {
        records(
            Rigging {
                n: face.positions.len(),
                joints: &face.joints,
                weights: &face.weights,
                sources,
            },
            self.joints.as_ref()?,
        )
    }

    /// `bind` is applied to the positions, the normals and the tangents. `joint_map[mesh joint]` is the joint of the skin records; an empty
    /// map is no map.
    pub fn new(bind: Option<Mat4>, joint_map: Option<&[u8]>) -> Self {
        Self {
            bind: bind.map(Bind::new),
            joints: joint_map.and_then(JointMap::new),
        }
    }
}

/// The box of the vertices seen so far, in their order.
#[derive(Clone, Copy, Debug)]
pub struct Bounds {
    pub min: Vec3,
    pub max: Vec3,
}

impl Default for Bounds {
    fn default() -> Self {
        Self {
            min: Vec3::splat(f32::MAX),
            max: Vec3::splat(f32::MIN),
        }
    }
}

/// The memory a thread keeps from one face to the next.
#[derive(Default)]
pub struct Builder {
    base: Vec<Vertex>,
    tangents: tangents::Scratch,
    order: order::Scratch,
    /// A face is under way. Found set at the start of the next one, it tells of a panic, after which nothing kept is trusted.
    busy: bool,
}

impl Builder {
    /// The vertices of `face` before their tangents, for [`Builder::finish`]. `None` when there is nothing to draw. The faces of a mesh go
    /// through here in their order, which decides the bits of the bounds; they can then be finished in any order, on any thread.
    pub fn vertices(face: &MeshFace, shared: &Shared, bounds: &mut Bounds) -> Option<Vec<Vertex>> {
        crate::vertices::vertices(face, shared.bind.as_ref(), &mut bounds.min, &mut bounds.max)
    }

    /// The geometry of `face`, or `None` when there is nothing to draw. `ordered`: its triangles in the order of the reference viewers,
    /// else in that of the asset.
    pub fn face(&mut self, face: &MeshFace, shared: &Shared, bounds: &mut Bounds, ordered: bool) -> Option<Geometry> {
        let mut base = std::mem::take(&mut self.base);
        let drawn = vertices_into(face, shared.bind.as_ref(), &mut bounds.min, &mut bounds.max, &mut base);
        let geometry = drawn.then(|| self.finish(face, &mut base, shared, ordered));
        self.base = base;
        geometry
    }

    /// The geometry of `face` from its `vertices`, whose content is lost.
    pub fn finish(&mut self, face: &MeshFace, vertices: &mut [Vertex], shared: &Shared, ordered: bool) -> Geometry {
        if std::mem::replace(&mut self.busy, true) {
            *self = Self {
                busy: true,
                ..Self::default()
            };
        }
        let bind = shared.matrix();
        let welded = tangents::generate(face, vertices, bind, &mut self.tangents);
        self.tangents.trim(face);
        // Without tangents of its own the face keeps its vertices, and the shader finds a frame per pixel where they carry none.
        let (vertices, mut indices, sources) = match welded {
            Some(w) => (w.vertices, w.indices, Some(w.sources)),
            None => (vertices.to_vec(), face.indices.clone(), None),
        };
        if ordered {
            order::reorder(&mut indices, vertices.len(), &mut self.order, None);
        }
        let skin = shared.skin(face, sources.as_deref());
        self.busy = false;
        Geometry { vertices, indices, skin }
    }
}
