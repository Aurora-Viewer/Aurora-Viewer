//! What the tests share: the comparisons with the plain decoder, and a writer of LLSD documents, sound or damaged.
#![allow(dead_code)]

pub mod plain;
pub mod surfaces;
pub mod tangents;

use aurora_mesh::cpu::{self, PATHS, Path};
use aurora_mesh::{DecodeError, MeshFace, MeshHeader, SkinInfo};
use std::sync::{Mutex, MutexGuard};

/// The switch of the paths is the process's: whoever moves it, or measures, holds this.
pub fn alone() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Runs `f` through each path that this processor has, one test at a time.
pub fn all_paths(mut f: impl FnMut(Path)) {
    let _alone = alone();
    for path in PATHS.into_iter().filter(|p| p.supported()) {
        cpu::force(Some(path));
        f(path);
    }
    cpu::force(None);
}

pub fn error(e: &impl std::fmt::Debug) -> String {
    format!("{e:?}")
}

fn bits<const N: usize>(v: &[[f32; N]]) -> Vec<[u32; N]> {
    v.iter().map(|a| a.map(f32::to_bits)).collect()
}

/// The fields of a face that differ, NaN compared by their bits.
pub fn face_difference(ours: &MeshFace, theirs: &MeshFace) -> Option<&'static str> {
    [
        ("positions", bits(&ours.positions) != bits(&theirs.positions)),
        ("normals", bits(&ours.normals) != bits(&theirs.normals)),
        ("uvs", bits(&ours.uvs) != bits(&theirs.uvs)),
        ("indices", ours.indices != theirs.indices),
        ("joints", ours.joints != theirs.joints),
        ("weights", bits(&ours.weights) != bits(&theirs.weights)),
        (
            "normalized_scale",
            ours.normalized_scale.map(|s| s.map(f32::to_bits)) != theirs.normalized_scale.map(|s| s.map(f32::to_bits)),
        ),
    ]
    .into_iter()
    .find_map(|(name, differs)| differs.then_some(name))
}

pub type Outcome<T> = Result<T, String>;

pub fn compare_lod(ours: Result<Vec<MeshFace>, DecodeError>, raw: &[u8]) -> Outcome<bool> {
    match (ours, plain::decode_lod(raw)) {
        (Ok(a), Ok(b)) if a.len() != b.len() => Err(format!("{} faces, not {}", a.len(), b.len())),
        (Ok(a), Ok(b)) => match a
            .iter()
            .zip(&b)
            .enumerate()
            .find_map(|(i, (a, b))| Some((i, face_difference(a, b)?)))
        {
            Some((i, field)) => Err(format!("face {i}: {field}")),
            None => Ok(true),
        },
        (Err(a), Err(b)) if a == b => Ok(false),
        (a, b) => Err(format!(
            "{:?}, not {:?}",
            a.map(|v| v.len()).map_err(|e| error(&e)),
            b.map(|v| v.len()).map_err(|e| error(&e))
        )),
    }
}

pub fn compare_skin(ours: Result<SkinInfo, DecodeError>, raw: &[u8]) -> Outcome<bool> {
    let m = |v: &[glam::Mat4]| v.iter().map(|m| m.to_cols_array().map(f32::to_bits)).collect::<Vec<_>>();
    match (ours, plain::decode_skin(raw)) {
        (Ok(a), Ok(b)) => [
            ("joint_names", a.joint_names != b.joint_names),
            ("inverse_bind", m(&a.inverse_bind) != m(&b.inverse_bind)),
            ("bind_shape", m(&[a.bind_shape]) != m(&[b.bind_shape])),
            ("alt_inverse_bind", m(&a.alt_inverse_bind) != m(&b.alt_inverse_bind)),
            ("pelvis_offset", a.pelvis_offset.to_bits() != b.pelvis_offset.to_bits()),
            ("lock_scale", a.lock_scale_if_joint_position != b.lock_scale_if_joint_position),
        ]
        .into_iter()
        .find_map(|(name, differs)| differs.then(|| name.to_owned()))
        .map_or(Ok(true), Err),
        (Err(a), Err(b)) if a == b => Ok(false),
        (a, b) => Err(format!(
            "{:?}, not {:?}",
            a.map(drop).map_err(|e| error(&e)),
            b.map(drop).map_err(|e| error(&e))
        )),
    }
}

pub fn compare_header(ours: Result<MeshHeader, DecodeError>, data: &[u8]) -> Outcome<bool> {
    match (ours, plain::parse_header(data)) {
        (Ok(a), Ok(b)) => {
            let same = a.header_size == b.header_size
                && a.lods == b.lods
                && a.skin == b.skin
                && a.physics_convex == b.physics_convex
                && a.physics_mesh == b.physics_mesh
                && a.version == b.version
                && a.creator == b.creator;
            if same { Ok(true) } else { Err(format!("{a:?}, not {b:?}")) }
        }
        (Err(a), Err(b)) if a == b => Ok(false),
        (a, b) => Err(format!("{:?}, not {:?}", a.map_err(|e| error(&e)), b.map_err(|e| error(&e)))),
    }
}

/// The face count the way a caller makes it: a probe of the first bytes, the whole section if that says nothing.
pub fn compare_count(raw: &[u8]) -> Outcome<bool> {
    let prefix = &raw[..raw.len().min(64)];
    let ours = if prefix.len() == raw.len() {
        aurora_mesh::lod_face_count(raw)
    } else {
        aurora_mesh::probe_face_count(prefix).and_then(|c| match c {
            aurora_mesh::FaceCount::Known(n) => Ok(n),
            aurora_mesh::FaceCount::NeedsWhole => aurora_mesh::lod_face_count(raw),
        })
    };
    match (ours, plain::face_count(raw, prefix)) {
        (Ok(a), Ok(b)) if a == b => Ok(true),
        (Err(a), Err(b)) if a == b => Ok(false),
        (a, b) => Err(format!("{:?}, not {:?}", a.map_err(|e| error(&e)), b.map_err(|e| error(&e)))),
    }
}

/// The reader against the one that makes a tree: the same end, or the same refusal.
pub fn compare_reader(raw: &[u8]) -> Outcome<bool> {
    let ours = aurora_mesh::llsd::validate(raw, aurora_mesh::COSTS).map(|v| v.1);
    match (ours, aurora_llsd::from_binary(raw).map(|v| v.1)) {
        (Ok(a), Ok(b)) if a == b => Ok(true),
        (Err(a), Err(b)) if error(&a) == error(&b) => Ok(false),
        (a, b) => Err(format!("{:?}, not {:?}", a.map_err(|e| error(&e)), b.map_err(|e| error(&e)))),
    }
}

pub struct Rng(pub u64);
impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    pub fn below(&mut self, n: usize) -> usize {
        ((self.next() >> 32) as usize * n) >> 32
    }
    pub fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
    pub fn pick<'a, T: ?Sized>(&mut self, of: &[&'a T]) -> &'a T {
        of[self.below(of.len())]
    }
}

/// A writer of documents.
#[derive(Default)]
pub struct Doc(pub Vec<u8>);
impl Doc {
    pub fn payload(&mut self, tag: u8, bytes: &[u8]) {
        self.0.push(tag);
        self.0.extend((bytes.len() as u32).to_be_bytes());
        self.0.extend(bytes);
    }
    pub fn open(&mut self, tag: u8, count: usize) {
        self.0.push(tag);
        self.0.extend((count as u32).to_be_bytes());
    }
    pub fn real(&mut self, v: f64) {
        self.0.push(b'r');
        self.0.extend(v.to_be_bytes());
    }
    pub fn date(&mut self, v: f64) {
        self.0.push(b'd');
        self.0.extend(v.to_le_bytes());
    }
    pub fn int(&mut self, v: i32) {
        self.0.push(b'i');
        self.0.extend(v.to_be_bytes());
    }
    pub fn key(&mut self, k: &str) {
        self.payload(b'k', k.as_bytes());
    }
}

const TEXTS: &[&str] = &[
    "",
    "0",
    "1",
    "-3",
    " 12 ",
    "+7",
    "1.5",
    "1e3",
    "1e400",
    "-1e39",
    "nan",
    "inf",
    "-Infinity",
    "0x10",
    "4294967297",
    "99999999999999999999",
    "true",
    "\u{a0}5",
    "00000000-0000-0000-0000-00000000000a",
    "0123456789abcdef0123456789ABCDEF",
    "{01234567-89ab-cdef-0123-456789abcdef}",
    "urn:uuid:01234567-89ab-cdef-0123-456789abcdef",
    "Urn:uUid:01234567-89ab-cdef-0123-456789abcdef",
    "01234567-89ab-cdef-0123_456789abcdef",
    "é",
    ".5",
    "5.",
    "1_0",
    "1e",
    "\t8\n",
];

pub fn real(rng: &mut Rng) -> f64 {
    match rng.below(12) {
        0 => f64::from_bits(rng.next()),
        1 => 0.0,
        2 => -0.0,
        3 => f64::NAN,
        4 => f64::from_bits(0x7ff0_0000_0000_0000 | (rng.next() & 0x800f_ffff_ffff_ffff)),
        5 => f64::INFINITY,
        6 => (rng.next() as i32) as f64,
        7 => 10f64.powi(rng.below(90) as i32 - 45),
        _ => (rng.next() as i64 as f64) / 9.2e18 * 2.0,
    }
}

/// Any value, containers included until `depth` runs out.
pub fn any(d: &mut Doc, rng: &mut Rng, depth: usize) {
    match rng.below(if depth == 0 { 13 } else { 17 }) {
        0 => d.0.push(b'!'),
        1 => d.0.push(b'1'),
        2 => d.0.push(b'0'),
        3 | 4 => d.int(if rng.one_in(2) {
            rng.below(70_000) as i32
        } else {
            rng.next() as i32
        }),
        5..8 => d.real(real(rng)),
        8 => d.date(real(rng)),
        9 => {
            d.0.push(b'u');
            for _ in 0..2 {
                d.0.extend(rng.next().to_le_bytes());
            }
        }
        10 => d.payload(b's', rng.pick(TEXTS).as_bytes()),
        11 => {
            let tag = b"slb"[rng.below(3)];
            let bytes = dirty(rng, 24);
            d.payload(tag, &bytes)
        }
        12 => d.payload(b'l', rng.pick(TEXTS).as_bytes()),
        13 | 14 => {
            let n = rng.below(5);
            d.open(b'[', n);
            for _ in 0..n {
                any(d, rng, depth - 1);
            }
            d.0.push(b']');
        }
        _ => {
            let n = rng.below(5);
            d.open(b'{', n);
            for _ in 0..n {
                let key = dirty(rng, 6);
                d.payload(b'k', &key);
                any(d, rng, depth - 1);
            }
            d.0.push(b'}');
        }
    }
}

/// Bytes that are often broken UTF-8.
pub fn dirty(rng: &mut Rng, max: usize) -> Vec<u8> {
    let n = rng.below(max + 1);
    (0..n)
        .map(|_| match rng.below(4) {
            0 => *rng.pick(&[&0xff, &0xc3, &0xe2, &0x82, &0xf0, &0x9f, &0x80, &0xed, &0xa0, &0xf4, &0x90]),
            _ => b' ' + rng.below(95) as u8,
        })
        .collect()
}

/// Damages a document: bytes, lengths, a cut or a splice. Offsets come from `spots`, or from anywhere when it is empty.
pub fn damage(doc: &mut Vec<u8>, rng: &mut Rng, spots: &[usize]) {
    for _ in 0..1 + rng.below(3) {
        if doc.is_empty() {
            return;
        }
        let at = if spots.is_empty() || rng.one_in(8) {
            rng.below(doc.len())
        } else {
            spots[rng.below(spots.len())].min(doc.len() - 1)
        };
        match rng.below(10) {
            0 => doc[at] ^= 1 << rng.below(8),
            1 | 2 => doc[at] = rng.next() as u8,
            3 | 4 => {
                doc[at] = *rng.pick(&[
                    &b'!', &b'1', &b'0', &b'i', &b'r', &b'd', &b'u', &b's', &b'l', &b'b', &b'[', &b'{', &b'k', &b']', &b'}', &0, &255,
                ])
            }
            5 => doc.truncate(at),
            6 => drop(doc.remove(at)),
            7 => doc.insert(at, rng.next() as u8),
            8 => {
                let n = rng.below(16).min(doc.len() - at);
                drop(doc.drain(at..at + n));
            }
            _ => doc[at] = doc[at].wrapping_add(*rng.pick(&[&1, &255, &2, &254, &6])),
        }
    }
}

/// Where the tags, lengths and keys of a sound document are: what a damage must hit to test the reader.
pub fn structure(doc: &[u8]) -> Vec<usize> {
    fn value(doc: &[u8], at: &mut usize, spots: &mut Vec<usize>) -> Option<()> {
        let tag = *doc.get(*at)?;
        spots.push(*at);
        *at += 1;
        let count = |at: &mut usize, spots: &mut Vec<usize>| {
            let n = u32::from_be_bytes(*doc.get(*at..)?.first_chunk()?) as usize;
            spots.extend(*at..*at + 4);
            *at += 4;
            Some(n)
        };
        match tag {
            b'i' => *at += 4,
            b'r' | b'd' => *at += 8,
            b'u' => *at += 16,
            b's' | b'l' | b'b' | b'k' => {
                let n = count(at, spots)?;
                spots.extend(*at..*at + n.min(20));
                *at += n;
            }
            b'[' => {
                for _ in 0..count(at, spots)? {
                    value(doc, at, spots)?;
                }
                spots.push(*at);
                *at += 1;
            }
            b'{' => {
                for _ in 0..count(at, spots)? {
                    value(doc, at, spots)?;
                    value(doc, at, spots)?;
                }
                spots.push(*at);
                *at += 1;
            }
            _ => {}
        }
        Some(())
    }
    let (mut at, mut spots) = (0, vec![]);
    let _ = value(doc, &mut at, &mut spots);
    spots.retain(|&s| s < doc.len());
    spots
}
