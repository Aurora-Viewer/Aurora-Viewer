// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Second Life viewer] newview/llmeshrepository.cpp
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llmeshrepository.h
//     Copyright (C) 2010-2013, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] llmath/llvolume.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] llprimitive/llmodel.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] llprimitive/llmodel.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/llmeshrepository.h
//     Copyright (C) 2010-2013, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, the mesh creator for
//     export)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The rules of the decoder in their plainest form, over a tree of the whole document: what every faster way must give, bit for bit. This
//! is the decoder Aurora had before, kept as the truth of the tests.
use aurora_llsd::{Llsd, LlsdError};
use aurora_mesh::{DecodeError, MeshFace, MeshHeader, SkinInfo};
use glam::Mat4;

const MAX_FACES: usize = 255;
const MAX_FACE_VERTICES: usize = 65535;
const MAX_SKIN_JOINTS: usize = 1024;

fn refused(e: LlsdError, what: &'static str) -> DecodeError {
    match e {
        LlsdError::Eof => DecodeError::Truncated(what),
        LlsdError::TooLarge => DecodeError::TooLarge(what),
        LlsdError::Invalid(why) => DecodeError::Llsd(why),
        other => panic!("not an error of the binary reader: {other}"),
    }
}

fn tree(raw: &[u8]) -> Result<Llsd, DecodeError> {
    aurora_llsd::from_binary(raw)
        .map(|v| v.0)
        .map_err(|e| refused(e, "mesh section llsd"))
}

pub fn parse_header(data: &[u8]) -> Result<MeshHeader, DecodeError> {
    let (hdr, header_size) = aurora_llsd::from_binary(data).map_err(|e| refused(e, "mesh header"))?;
    if !hdr.is_map() {
        return Err(DecodeError::Invalid("mesh header is not a map"));
    }
    let version = hdr["version"].as_i32();
    if version > 999 {
        return Err(DecodeError::UnsupportedVersion(version));
    }
    if hdr.has("404") {
        return Err(DecodeError::Invalid("mesh header marked 404"));
    }
    let range = |key: &str| -> Option<(usize, usize)> {
        let (offset, size) = (hdr[key]["offset"].as_i32(), hdr[key]["size"].as_i32());
        (offset >= 0 && size > 0).then(|| (header_size + offset as usize, size as usize))
    };
    let lods = ["lowest_lod", "low_lod", "medium_lod", "high_lod"].map(range);
    if lods.iter().all(Option::is_none) {
        return Err(DecodeError::Invalid("mesh header has no LOD"));
    }
    Ok(MeshHeader {
        header_size,
        lods,
        skin: range("skin"),
        physics_convex: range("physics_convex"),
        physics_mesh: range("physics_mesh"),
        version,
        creator: *hdr["creator"].as_uuid().as_bytes(),
    })
}

pub fn decode_lod(raw: &[u8]) -> Result<Vec<MeshFace>, DecodeError> {
    let tree = tree(raw)?;
    let Llsd::Array(faces) = &tree else {
        return Err(DecodeError::Invalid("mesh LOD is not an array"));
    };
    if faces.is_empty() {
        return Err(DecodeError::Invalid("mesh LOD has no faces"));
    }
    faces.iter().take(MAX_FACES).map(face).collect()
}

/// `N` numbers per vertex, a word that is missing counting as 0.
fn vectors<const N: usize>(bytes: &[u8], count: usize, min: [f32; N], max: [f32; N]) -> Vec<[f32; N]> {
    let word = |i: usize| bytes.get(2 * i..2 * i + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
    let one = |i: usize, k: usize| (f32::from(word(i * N + k)) / 65535.0) * (max[k] - min[k]) + min[k];
    (0..count).map(|i| std::array::from_fn(|k| one(i, k))).collect()
}

fn face(sm: &Llsd) -> Result<MeshFace, DecodeError> {
    let mut face = MeshFace::default();
    if sm.has("NoGeometry") {
        return Ok(face);
    }
    let [positions, normals, uvs, triangles] = ["Position", "Normal", "TexCoord0", "TriangleList"].map(|k| sm[k].as_binary());
    let vertices = positions.len() / 6;
    let triangles = triangles.as_chunks::<6>().0;
    if triangles.is_empty() || vertices == 0 {
        return Ok(face);
    }
    if vertices > MAX_FACE_VERTICES {
        return Err(DecodeError::TooLarge("mesh face vertex count"));
    }
    for t in triangles {
        let t = [[t[0], t[1]], [t[2], t[3]], [t[4], t[5]]].map(u16::from_le_bytes);
        if t.iter().all(|&v| usize::from(v) < vertices) {
            face.indices.extend(t);
        }
    }
    if face.indices.is_empty() {
        return Ok(face);
    }
    if sm.has("NormalizedScale") {
        let s = sm["NormalizedScale"].as_vec3();
        face.normalized_scale = s.iter().all(|v| v.is_finite() && *v > 0.0).then_some(s);
    }
    let domain = &sm["PositionDomain"];
    face.positions = vectors(positions, vertices, domain["Min"].as_vec3(), domain["Max"].as_vec3());
    if !normals.is_empty() {
        face.normals = vectors(normals, vertices, [-1.0; 3], [1.0; 3]);
    }
    if !uvs.is_empty() {
        let [min, max] = ["Min", "Max"].map(|k| {
            let v = &sm["TexCoord0Domain"][k];
            [v.at(0).as_f32(), v.at(1).as_f32()]
        });
        face.uvs = vectors(uvs, vertices, min, max);
    }
    if sm.has("Weights") {
        (face.joints, face.weights) = weights(sm["Weights"].as_binary(), vertices);
    }
    Ok(face)
}

fn weights(mut w: &[u8], vertices: usize) -> (Vec<[u8; 4]>, Vec<[f32; 4]>) {
    const FULL: [f32; 4] = [1.0, 0.0, 0.0, 0.0];
    let (mut joints, mut weights) = (vec![], vec![]);
    while !w.is_empty() && joints.len() < vertices {
        let (mut j, mut a) = ([0; 4], [0.0; 4]);
        for k in 0..4 {
            match w {
                [0xff, rest @ ..] => {
                    w = rest;
                    break;
                }
                [joint, lo, hi, rest @ ..] => {
                    j[k] = *joint;
                    a[k] = (f32::from(u16::from_le_bytes([*lo, *hi])) / 65535.0).clamp(0.001, 0.999);
                    w = rest;
                }
                _ => {
                    w = &[];
                    break;
                }
            }
        }
        if a[1] == 0.0 {
            a = FULL;
        } else {
            let sum: f32 = a.iter().sum();
            a = a.map(|v| v / sum);
        }
        joints.push(j);
        weights.push(a);
    }
    joints.resize(vertices, [0; 4]);
    weights.resize(vertices, FULL);
    (joints, weights)
}

fn matrix(v: &Llsd) -> Mat4 {
    Mat4::from_cols_array(&std::array::from_fn(|i| v.at(i).as_f32()))
}

pub fn decode_skin(raw: &[u8]) -> Result<SkinInfo, DecodeError> {
    let skin = tree(raw)?;
    if !skin.is_map() {
        return Err(DecodeError::Invalid("mesh skin is not a map"));
    }
    let lists = ["joint_names", "inverse_bind_matrix", "alt_inverse_bind_matrix"];
    if lists.iter().any(|k| skin[*k].len() > MAX_SKIN_JOINTS) {
        return Err(DecodeError::TooLarge("mesh skin joint count"));
    }
    let matrices = |k: &str| -> Vec<Mat4> { skin[k].as_array().iter().map(matrix).collect() };
    let mut info = SkinInfo {
        joint_names: skin["joint_names"].as_array().iter().map(Llsd::to_string_value).collect(),
        inverse_bind: matrices("inverse_bind_matrix"),
        bind_shape: Mat4::IDENTITY,
        alt_inverse_bind: matrices("alt_inverse_bind_matrix"),
        pelvis_offset: skin["pelvis_offset"].as_f32(),
        lock_scale_if_joint_position: skin["lock_scale_if_joint_position"].as_bool(),
    };
    if skin.has("inverse_bind_matrix") && info.joint_names.len() != info.inverse_bind.len() {
        info.joint_names.clear();
        info.inverse_bind.clear();
    }
    if skin.has("bind_shape_matrix") {
        let shape = matrix(&skin["bind_shape_matrix"]);
        if shape.to_cols_array().iter().all(|v| v.abs() <= (1u64 << 60) as f32) {
            info.bind_shape = shape;
        }
    }
    Ok(info)
}

/// The number of faces of a section, of which `prefix` is the start, or the whole.
pub fn face_count(raw: &[u8], prefix: &[u8]) -> Result<usize, DecodeError> {
    if prefix.len() < raw.len() {
        let rest = prefix.strip_prefix(b"<? LLSD/Binary ?>").map_or(prefix, <[u8]>::trim_ascii_start);
        if let [b'[', a, b, c, d, ..] = rest {
            return match u32::from_be_bytes([*a, *b, *c, *d]) as usize {
                0 | 0x1ff_fffb.. => Err(DecodeError::Invalid("invalid mesh face count")),
                n => Ok(n.min(MAX_FACES)),
            };
        }
        if rest.first().is_some_and(|c| *c != b'[') && !b"<? LLSD/Binary ?>".starts_with(rest) {
            return Err(DecodeError::Invalid("mesh LOD is not an array"));
        }
    }
    decode_lod(raw).map(|f| f.len())
}
