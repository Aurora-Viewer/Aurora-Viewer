//! Optional skinning tables for immutable imported faces.
//! The background job and the GPU both use the final vertex numbering.

use crate::arena::{GeometryArena, MeshAlloc};
use crate::types::SkinVertex;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const LIMIT: usize = 2 * 1024 * 1024;
const RATIO: usize = 16;
const MAX_KEYS: usize = 2048;
const MIN_INDICES: usize = 24_576; // matches the GPU selection pass

/// Shared by the device and its workers. Inactive devices keep None.
#[derive(Clone)]
pub struct SkinSlotWeights(Arc<AtomicUsize>);

struct Charge {
    held: Arc<AtomicUsize>,
    bytes: usize,
}

impl Charge {
    fn grow(&mut self, total: usize) -> Option<()> {
        let extra = total - self.bytes;
        self.held
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| (n + extra <= LIMIT).then_some(n + extra))
            .ok()?;
        self.bytes = total;
        Some(())
    }

    fn resize(&mut self, words: &mut Vec<u32>, len: usize) -> Option<()> {
        self.grow(cost(len))?;
        words.try_reserve_exact(len - words.len()).ok()?;
        words.resize(len, 0);
        Some(())
    }
}

impl Drop for Charge {
    fn drop(&mut self) {
        self.held.fetch_sub(self.bytes, Ordering::Relaxed);
    }
}

/// Four u8 slots per word for up to 256 keys, otherwise two u16 slots.
/// Followed by two u16 representatives per word. Low bits first. All indices are local.
pub struct SkinSlotSample {
    pub(crate) words: Box<[u32]>,
    pub(crate) key_count: u32,
    pub(crate) covered: u32,
    indices: u32,
    charge: Charge,
}

#[derive(Clone)]
pub(crate) struct Face {
    pub mesh: MeshAlloc,
    pub data: Arc<SkinSlotSample>,
}

fn cost(words: usize) -> usize {
    192 + 4 * words
}

impl SkinSlotWeights {
    pub fn configure(enabled: bool) -> Option<Self> {
        enabled.then(|| Self(Arc::new(AtomicUsize::new(0))))
    }

    fn reserve(&self, bytes: usize) -> Option<Charge> {
        let mut charge = Charge {
            held: self.0.clone(),
            bytes: 0,
        };
        charge.grow(bytes)?;
        Some(charge)
    }

    pub fn prepare(&self, skin: &[SkinVertex], indices: &[u16]) -> Option<SkinSlotSample> {
        let n = skin.len();
        if !(4096..=65536).contains(&n) || indices.len() < (3 * n).max(MIN_INDICES) || !indices.len().is_multiple_of(3) {
            return None;
        }
        let index_count = u32::try_from(indices.len()).ok()?;
        let cap = (n / RATIO).min(MAX_KEYS);
        let mut words = Vec::new();
        let mut charge = Charge {
            held: self.0.clone(),
            bytes: 0,
        };
        charge.resize(&mut words, n.div_ceil(4))?;
        // Bounded scratch per worker. No retained dictionary, second pass
        // over the weights, or provisional charge for a wide table.
        let mut lookup = [0u32; 8192];
        let mut first = [0u32; MAX_KEYS / 2];
        let mut count = 0usize;
        let mut i = 0;
        while i < n {
            let input = skin[i];
            let key = (input.joints, input.weights);
            let start = bucket(input);
            let mut probe = 0;
            let slot = loop {
                let item = &mut lookup[(start + probe) & 8191];
                if *item == 0 {
                    if count == cap {
                        return None;
                    }
                    if count == 256 {
                        // Only the already written slots need widening.
                        // Walk backwards so each read precedes its overwrite.
                        charge.resize(&mut words, n.div_ceil(2))?;
                        let dst = bytemuck::cast_slice_mut::<u32, u16>(&mut words);
                        // The first wider key reserves one extra u16 after the prefix,
                        // enough to widen its final pair even if i is odd.
                        for j in (0..i.div_ceil(2)).rev() {
                            let [a, b] = dst[j].to_ne_bytes();
                            dst[2 * j] = u16::from(a);
                            dst[2 * j + 1] = u16::from(b);
                        }
                    }
                    first[count / 2] |= (i as u32) << ((count & 1) * 16);
                    count += 1;
                    *item = ((count as u32) << 16) | i as u32;
                    break (count - 1) as u16;
                }
                let prior = skin[*item as u16 as usize];
                if (prior.joints, prior.weights) == key {
                    break ((*item >> 16) - 1) as u16;
                }
                probe += 1;
                if probe == 32 {
                    return None;
                }
            };
            let mut end = i + 1;
            while end < n && (skin[end].joints, skin[end].weights) == key {
                end += 1;
            }
            if count <= 256 {
                let dst = bytemuck::cast_slice_mut::<u32, u8>(&mut words);
                if end == i + 1 {
                    dst[i] = slot as u8;
                } else {
                    dst[i..end].fill(slot as u8);
                }
            } else {
                let dst = bytemuck::cast_slice_mut::<u32, u16>(&mut words);
                if end == i + 1 {
                    dst[i] = slot;
                } else {
                    dst[i..end].fill(slot);
                }
            }
            i = end;
        }
        if n < 65536 && usize::from(indices.iter().copied().max()?) >= n {
            return None;
        }
        if cfg!(target_endian = "big") {
            for word in &mut words {
                *word = if count <= 256 { word.swap_bytes() } else { word.rotate_left(16) };
            }
        }
        let slots = words.len();
        let len = count.div_ceil(2);
        charge.resize(&mut words, slots + len)?;
        words[slots..].copy_from_slice(&first[..len]);
        Some(SkinSlotSample {
            words: words.into_boxed_slice(),
            key_count: count as u32,
            covered: n as u32,
            indices: index_count,
            charge,
        })
    }
}

fn bucket(s: SkinVertex) -> usize {
    let [j, a, b] = bytemuck::cast::<_, [u32; 3]>(s);
    let mix = j.wrapping_mul(0x9e3779b1) ^ a.wrapping_mul(0x85ebca77) ^ b.wrapping_mul(0xc2b2ae3d);
    ((mix ^ (mix >> 16)).wrapping_mul(0x7feb352d) >> 19) as usize
}

/// Successful skinned mesh uploads on this device. Each LOD is counted
/// once per upload. Poses sharing its geometry do not multiply the totals.
#[derive(Clone, Copy, Default, Debug)]
pub struct SkinSlotCounts {
    pub faces: u64,
    pub vertices: u64,
    pub triangles: u64,
    pub installed_faces: u64,
    pub installed_vertices: u64,
    pub installed_triangles: u64,
    pub covered: u64,
    pub keys: u64,
    /// Snapshot including pending jobs and older frames still owning a table.
    pub held_bytes: usize,
    /// The latest asynchronous culling sample. Faces and triangles are
    /// inputs to shared-weight draws, matrices are evaluated once each.
    pub sequence: u64,
    pub draws: u32,
    pub drawn_triangles: u32,
    pub matrices: u32,
}

#[derive(Default)]
pub(crate) struct Slots {
    counts: SkinSlotCounts,
    pub(crate) source: Option<SkinSlotWeights>,
    pub(crate) faces: Option<Arc<Vec<Face>>>,
}

impl Slots {
    // Successful installs are monotonic even if a mesh reuses an offset.
    pub(crate) fn installed(&self) -> u64 {
        self.counts.installed_faces
    }

    pub(crate) fn forget(&mut self, mesh: MeshAlloc) {
        if let Some(faces) = self.faces.as_mut()
            && let Ok(i) = faces.binary_search_by_key(&mesh.vertex_offset, |f| f.mesh.vertex_offset)
        {
            debug_assert_eq!(faces[i].mesh, mesh);
            if faces.len() == 1 {
                self.faces = None;
            } else {
                Arc::make_mut(faces).remove(i);
            }
        }
    }
}

impl GeometryArena {
    pub fn skin_slots_enabled(&self) -> bool {
        self.skin_slots.source.is_some()
    }

    pub fn skin_slot_counts(&self) -> Option<SkinSlotCounts> {
        let source = self.skin_slots.source.as_ref()?;
        Some(SkinSlotCounts {
            held_bytes: source.0.load(Ordering::Relaxed),
            ..self.skin_slots.counts
        })
    }

    pub fn remember_skin_slots(&mut self, mesh: MeshAlloc, table: Option<SkinSlotSample>, deferred: Option<(&[SkinVertex], &[u16])>) {
        let slots = &mut self.skin_slots;
        let Some(source) = &slots.source else {
            return;
        };
        let counts = &mut slots.counts;
        counts.faces += 1;
        counts.vertices += u64::from(mesh.vertex_count);
        counts.triangles += u64::from(mesh.index_count / 3);
        let Some(mut data) = table.or_else(|| deferred.and_then(|(skin, indices)| source.prepare(skin, indices))) else {
            return;
        };
        if data.covered != mesh.vertex_count || data.indices != mesh.index_count {
            return;
        }
        // CPU results surviving recovery must fit the current device first.
        if !Arc::ptr_eq(&source.0, &data.charge.held) {
            let Some(charge) = source.reserve(data.charge.bytes) else {
                return;
            };
            data.charge = charge;
        }
        counts.installed_faces += 1;
        counts.installed_vertices += u64::from(mesh.vertex_count);
        counts.installed_triangles += u64::from(mesh.index_count / 3);
        counts.covered += u64::from(data.covered);
        counts.keys += u64::from(data.key_count);
        let faces = Arc::make_mut(slots.faces.get_or_insert_with(Default::default));
        let face = Face {
            mesh,
            data: Arc::new(data),
        };
        match faces.binary_search_by_key(&mesh.vertex_offset, |f| f.mesh.vertex_offset) {
            Ok(i) => faces[i] = face,
            Err(i) => faces.insert(i, face),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(second: u16) -> SkinVertex {
        SkinVertex {
            joints: [4, 7, 9, 8],
            weights: [u16::MAX - second, 0, second, 0],
        }
    }

    #[test]
    fn exact_representatives_include_zero_weight_joints_and_the_last_vertex() {
        let source = SkinSlotWeights::configure(true).unwrap();
        let indices: Vec<_> = (0..196608).map(|i| i as u16).collect();
        for keys in [1usize, 2, 127, 254, 255, 256, 257, 512, 1024, 2048] {
            let mut skin: Vec<_> = (0..65536).map(|i| pair((i % (keys - 1).max(1)) as u16)).collect();
            // The very last vertex introduces a key, even though its changed joint has zero weight.
            if keys > 1 {
                skin[65535].joints[1] = 23;
            }
            let table = source.prepare(&skin, &indices).unwrap();
            assert_eq!((table.key_count, table.covered), (keys as u32, 65536));
            let per_word = if keys <= 256 { 4 } else { 2 };
            let base = skin.len().div_ceil(per_word);
            assert_eq!(table.words.len(), base + keys.div_ceil(2));
            for (i, s) in skin.iter().enumerate() {
                let width = 32 / per_word;
                let id = ((table.words[i / per_word] >> ((i % per_word) * width)) & ((1 << width) - 1)) as usize;
                assert!(id < keys);
                let first = (table.words[base + id / 2] >> ((id & 1) * 16)) as u16;
                assert_eq!(
                    usize::from(first),
                    if keys > 1 && i == 65535 { 65535 } else { i % (keys - 1).max(1) }
                );
                assert_eq!(bytemuck::bytes_of(&skin[usize::from(first)]), bytemuck::bytes_of(s));
            }
        }
        let skin: Vec<_> = (0..65536).map(|i| pair((i % 2049) as u16)).collect();
        assert!(source.prepare(&skin, &indices).is_none());
        assert_eq!(source.0.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn invalid_indices_or_too_many_keys_disqualify_the_whole_face() {
        let source = SkinSlotWeights::configure(true).unwrap();
        let mut indices: Vec<_> = (0..24576).map(|i| (i % 4097) as u16).collect();
        let mut skin: Vec<_> = (0..4097).map(|i| pair((i % 256) as u16)).collect();
        let sample = source.prepare(&skin, &indices).unwrap();
        assert_eq!((sample.key_count, sample.covered), (256, 4097));
        drop(sample);
        assert!(source.prepare(&skin, &indices[1..]).is_none());
        indices[42] = 4097;
        assert!(source.prepare(&skin, &indices).is_none());
        indices[42] = 4096;
        skin[4096] = pair(256);
        assert!(source.prepare(&skin, &indices).is_none());
        assert_eq!(source.0.load(Ordering::Relaxed), 0);
    }
    #[test]
    fn the_exact_size_is_sufficient_and_a_shortage_is_fully_refunded() {
        let source = SkinSlotWeights::configure(true).unwrap();
        let n = 9001usize;
        let indices: Vec<_> = (0..3 * n).map(|i| (i % n) as u16).collect();
        for keys in [1usize, 255, 256, 257, 281, 562] {
            let skin: Vec<_> = (0..n).map(|i| pair((i % keys) as u16)).collect();
            let need = cost(n.div_ceil(if keys <= 256 { 4 } else { 2 }) + keys.div_ceil(2));
            let held = source.reserve(LIMIT - need).unwrap();
            let one = source.reserve(1).unwrap();
            assert!(source.prepare(&skin, &indices).is_none());
            drop(one);
            let sample = source.prepare(&skin, &indices).unwrap();
            assert_eq!(sample.charge.bytes, need);
            assert_eq!(source.0.load(Ordering::Relaxed), LIMIT);
            drop((held, sample));
            assert_eq!(source.0.load(Ordering::Relaxed), 0);
        }
    }

    #[test]
    fn a_reused_mesh_offset_does_not_inherit_the_previous_table() {
        let src = SkinSlotWeights::configure(true).unwrap();
        let indices: Vec<_> = (0..24_576u16).map(|i| i % 4096).collect();
        let sample = |v| Arc::new(src.prepare(&vec![pair(v); 4096], &indices).unwrap());
        let mesh = MeshAlloc {
            vertex_offset: 24000,
            index_offset: 75000,
            vertex_count: 4096,
            index_count: 24576,
        };
        let other = MeshAlloc {
            vertex_offset: 50000,
            index_offset: 150000,
            ..mesh
        };
        let mut slots = Slots {
            source: Some(src.clone()),
            faces: Some(Arc::new(vec![
                Face { mesh, data: sample(1) },
                Face {
                    mesh: other,
                    data: sample(2),
                },
            ])),
            ..Default::default()
        };
        let frame = slots.faces.clone().unwrap();
        let cache = Arc::downgrade(&frame);
        slots.forget(mesh);
        let pending = slots.faces.as_mut().unwrap();
        Arc::make_mut(pending).insert(0, Face { mesh, data: sample(3) });
        assert!(!std::sync::Weak::ptr_eq(&cache, &Arc::downgrade(pending)));
        assert!(!Arc::ptr_eq(&frame[0].data, &pending[0].data));
        assert!(Arc::ptr_eq(&frame[1].data, &pending[1].data));
        let next = Arc::downgrade(pending);
        slots.forget(other);
        assert!(next.upgrade().is_none());
        slots.forget(mesh);
        assert!(slots.faces.is_none());
        assert!(src.0.load(Ordering::Relaxed) > 0);
        drop(frame);
        assert_eq!(src.0.load(Ordering::Relaxed), 0);
    }
}
