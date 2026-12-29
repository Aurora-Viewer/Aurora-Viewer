// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llmeshrepository.cpp
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! What is held of a mesh asset: the parts of it downloaded or read so far,
//! each at its place in the asset, and their disk cache file.
//!
//! A mesh is no longer downloaded whole: its header first, then only the
//! blocks that are drawn (a level of detail, the skin), as Firestorm does
//! (`LLMeshRepoThread::fetchMeshHeader` / `fetchMeshLOD` /
//! `fetchMeshSkinInfo`, llmeshrepository.cpp). A block is always read from
//! one contiguous part. Replies are kept as they came except for a block
//! split across the initial prefix and its continuation (joined on a worker).
//!
//! Cache file: a whole asset is written as it is (as before, so older cache
//! files stay valid); a partial one as `AMSH`, a version byte, the number of
//! parts, then each part as its start, its length and its bytes (little
//! endian). Firestorm writes the blocks at their offsets in a sparse file
//! with flags for those present; one file of parts does the same without
//! holes. That was before the pack of meshes, which keeps each part as it comes
//! (`mesh_pack.rs`): such files are still read, and written for what the pack
//! does not take, or when there is none.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use aurora_assets::{AssetError, MeshFace};

const MAGIC: &[u8; 4] = b"AMSH";
const VERSION: u8 = 1;
/// A cache file is not believed past this many parts.
const MOST_PARTS: usize = 64;

/// Parts of a mesh asset, by their start in the asset.
#[derive(Clone, Debug, Default)]
pub struct MeshBytes {
    parts: Vec<(usize, Arc<Vec<u8>>)>,
    /// The whole asset is held (downloaded or read in one piece).
    whole: bool,
}

/// Some bytes of an asset, from `start` on, in the reply that brought them.
#[derive(Clone)]
pub(super) struct Piece {
    pub start: usize,
    part: Arc<Vec<u8>>,
    range: std::ops::Range<usize>,
}

impl AsRef<[u8]> for Piece {
    fn as_ref(&self) -> &[u8] {
        &self.part[self.range.clone()]
    }
}

impl Piece {
    /// The bytes of all of them, one after the other: those of a single one stay
    /// where they are.
    pub(super) fn together(pieces: &[Piece]) -> Piece {
        if let [piece] = pieces {
            return piece.clone();
        }
        let bytes = pieces.iter().map(AsRef::as_ref).collect::<Vec<_>>().concat();
        Piece {
            start: 0,
            range: 0..bytes.len(),
            part: Arc::new(bytes),
        }
    }
}

/// A block and the reply that holds it. Keeping the reply identifiable
/// lets the LOD reader reuse bytes when a second job needs the same block.
pub(super) struct MeshBlock<'a> {
    part: &'a Arc<Vec<u8>>,
    range: std::ops::Range<usize>,
}

impl MeshBlock<'_> {
    pub(super) fn small(&self) -> bool {
        self.range.len() <= 64 * 1024
    }

    /// `most`: a level of more bytes, once inflated, comes back whole.
    pub(super) fn decode_each(&self, most: usize, each: &mut dyn FnMut(&MeshFace)) -> Result<Option<Vec<MeshFace>>, AssetError> {
        aurora_assets::mesh::decode_mesh_lod_each(self.part, self.range.clone(), most, each)
    }

    pub(super) fn decode_lod(&self) -> Result<Vec<MeshFace>, AssetError> {
        aurora_assets::mesh::decode_mesh_lod_part(self.part, self.range.clone())
    }
}

impl MeshBytes {
    pub fn whole(data: Arc<Vec<u8>>) -> Self {
        MeshBytes {
            parts: vec![(0, data)],
            whole: true,
        }
    }

    pub fn is_whole(&self) -> bool {
        self.whole
    }

    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// Bytes held, overlaps counted twice.
    pub fn held(&self) -> usize {
        self.parts.iter().map(|(_, p)| p.len()).sum()
    }

    /// Each part, with its start in the asset.
    pub(super) fn parts(&self) -> impl Iterator<Item = (usize, &[u8])> {
        self.parts.iter().map(|(start, part)| (*start, part.as_slice()))
    }

    /// What is held beside the ranges `(start, length)` of the asset that are
    /// `known`: each byte once, in as many pieces as it takes.
    pub(super) fn beyond(&self, known: impl IntoIterator<Item = (usize, usize)>) -> Vec<Piece> {
        let ends = |(start, len): (usize, usize)| (start, start.saturating_add(len));
        let mut known: Vec<_> = known.into_iter().map(ends).collect();
        let mut pieces = Vec::new();
        for (start, part) in &self.parts {
            let (mut at, end) = (*start, start + part.len());
            known.sort_unstable();
            // (a last one, of nothing, for what follows them all)
            for &(from, to) in known.iter().chain([&(end, end)]) {
                let upto = from.min(end);
                if at < upto {
                    pieces.push(Piece {
                        start: at,
                        part: part.clone(),
                        range: at - start..upto - start,
                    });
                }
                at = at.max(to);
            }
            known.push((*start, end));
        }
        pieces
    }

    /// What these pieces of an asset are together, each of them `(start,
    /// bytes)`. Those that touch or overlap make one part: a block is read from
    /// one part alone, and may have come in two pieces.
    pub(super) fn joined(mut pieces: Vec<(usize, &[u8])>) -> Self {
        pieces.retain(|(_, piece)| !piece.is_empty());
        pieces.sort_unstable_by_key(|(start, _)| *start);
        let mut bytes = Self::default();
        let mut rest = &pieces[..];
        while let Some(&(start, _)) = rest.first() {
            let (mut end, mut count) = (start, 0);
            while let Some((from, piece)) = rest.get(count).filter(|(from, _)| *from <= end) {
                (end, count) = (end.max(from + piece.len()), count + 1);
            }
            let (touching, after) = rest.split_at(count);
            let mut part = Vec::with_capacity(end - start);
            for (from, piece) in touching {
                // (an asset never changes: what two of them have is the same)
                part.extend_from_slice(piece.get(start + part.len() - from..).unwrap_or_default());
            }
            bytes.parts.push((start, Arc::new(part)));
            rest = after;
        }
        bytes
    }

    /// A queued snapshot keeps the underlying allocations alive, even
    /// after the scene has released its own copies of the shared parts.
    pub(super) fn capacity(&self) -> usize {
        self.parts.iter().fold(0usize, |total, (_, bytes)| {
            total.saturating_add(bytes.capacity()).saturating_add(64)
        })
    }

    /// Keep a part: one that another holds already is dropped, those it
    /// holds go.
    pub fn add(&mut self, start: usize, data: Arc<Vec<u8>>) {
        if data.is_empty() {
            return;
        }
        let Some(end) = start.checked_add(data.len()) else {
            return;
        };
        if self.parts.iter().any(|(s, p)| *s <= start && s + p.len() >= end) {
            return;
        }
        self.parts.retain(|(s, p)| !(*s >= start && s + p.len() <= end));
        let at = self.parts.partition_point(|(s, _)| *s < start);
        self.parts.insert(at, (start, data));
    }

    /// The bytes of `(start, len)`, when one part holds all of them.
    pub fn section(&self, range: (usize, usize)) -> Option<&[u8]> {
        self.block(range).map(|block| &block.part[block.range])
    }

    pub(super) fn block(&self, (start, len): (usize, usize)) -> Option<MeshBlock<'_>> {
        let end = start.checked_add(len)?;
        self.parts
            .iter()
            .find(|(s, p)| *s <= start && end - s <= p.len())
            .map(|(s, p)| MeshBlock {
                part: p,
                range: start - s..end - s,
            })
    }

    /// A block often starts inside the initial 8 or 32 KiB request.
    /// Keep a single contiguous input for the decoder but fetch only its
    /// missing suffix. Do not copy large replies to save a short overlap.
    pub(super) fn prefix(&self, (start, len): (usize, usize)) -> Option<&Arc<Vec<u8>>> {
        let (offset, data) = self.parts.first()?;
        (*offset == 0
            && data.len() <= 32 << 10
            && len <= 1 << 20
            && data.len().saturating_sub(start) >= 1024
            && data.len() < start.checked_add(len)?)
        .then_some(data)
    }

    pub(super) fn request(&self, range: (usize, usize)) -> (usize, usize) {
        if let Some(prefix) = self.prefix(range) {
            (prefix.len(), range.1 - (prefix.len() - range.0))
        } else {
            range
        }
    }

    /// One LOD may have extended the prefix while another reply was
    /// in flight. Join only up to the start actually returned by the CDN.
    pub(super) fn continuation(&self, (start, len): (usize, usize), offset: usize) -> Option<Arc<Vec<u8>>> {
        let (at, first) = self.parts.first()?;
        (*at == 0 && start < offset && offset < start.checked_add(len)? && offset <= 32 << 10 && offset <= first.len())
            .then(|| first.clone())
    }
    pub(super) fn downloaded(offset: usize, data: Vec<u8>, prefix: Option<Arc<Vec<u8>>>) -> Self {
        let mut bytes = Self::default();
        if let Some(prefix) = prefix.as_ref().and_then(|first| first.get(..offset)) {
            let mut joined = Vec::with_capacity(prefix.len() + data.len());
            joined.extend_from_slice(prefix);
            joined.extend_from_slice(&data);
            bytes.add(0, Arc::new(joined));
        } else {
            bytes.add(offset, Arc::new(data));
        }
        bytes
    }

    pub fn holds(&self, range: (usize, usize)) -> bool {
        self.section(range).is_some()
    }

    pub fn into_parts(self) -> Vec<(usize, Arc<Vec<u8>>)> {
        self.parts
    }

    /// Add what `other` holds: a whole asset holds everything.
    pub fn merge(&mut self, other: MeshBytes) {
        if self.whole {
            return;
        }
        if other.whole {
            *self = other;
            return;
        }
        for (start, data) in other.parts {
            self.add(start, data);
        }
    }

    /// Write what is held to the cache file at `path`, with what the file
    /// already holds: a file is never replaced by less (a whole asset by a
    /// few blocks, after a read of it that failed; or the blocks of a later
    /// write by those of an earlier one finishing after it, the writes being
    /// jobs). Nothing is written when the file already holds it all.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let _one = one_writer(path);
        let Some(mut held) = crate::cache::read(path).ok().and_then(MeshBytes::decode) else {
            return self.write(path);
        };
        let before = (held.whole, held.parts.len(), held.held());
        held.merge(self.clone());
        if (held.whole, held.parts.len(), held.held()) == before {
            return Ok(());
        }
        held.write(path)
    }

    fn write(&self, path: &Path) -> std::io::Result<()> {
        // Whole assets already have the on-disk layout. Large ones are
        // sealed in chunks, so no additional full-sized copy is needed.
        if self.whole
            && let Some(data) = self.first()
        {
            return crate::cache::write_queued(path, data);
        }
        crate::cache::write_queued(path, &self.encode())
    }

    /// The part that starts the asset (its header).
    pub fn first(&self) -> Option<&[u8]> {
        self.parts.first().filter(|(s, _)| *s == 0).map(|(_, p)| p.as_slice())
    }

    /// The cache file of what is held.
    pub fn encode(&self) -> Vec<u8> {
        if self.whole
            && let Some((0, data)) = self.parts.first()
        {
            return data.as_ref().clone();
        }
        let mut out = Vec::with_capacity(self.held() + 9 + 16 * self.parts.len());
        out.extend_from_slice(MAGIC);
        out.push(VERSION);
        out.extend_from_slice(&(self.parts.len() as u32).to_le_bytes());
        for (start, data) in &self.parts {
            out.extend_from_slice(&(*start as u64).to_le_bytes());
            out.extend_from_slice(&(data.len() as u64).to_le_bytes());
            out.extend_from_slice(data);
        }
        out
    }

    /// What a cache file holds: its parts, or a whole asset (any file
    /// without the magic, as written before parts were kept). None when the
    /// file is damaged.
    pub fn decode(file: Vec<u8>) -> Option<Self> {
        if !file.starts_with(MAGIC) {
            return (!file.is_empty()).then(|| MeshBytes::whole(Arc::new(file)));
        }
        let mut at = MAGIC.len();
        let take = |at: &mut usize, n: usize| -> Option<&[u8]> {
            let bytes = file.get(*at..at.checked_add(n)?)?;
            *at += n;
            Some(bytes)
        };
        if take(&mut at, 1)? != [VERSION] {
            return None;
        }
        let count = u32::from_le_bytes(take(&mut at, 4)?.try_into().ok()?) as usize;
        if count > MOST_PARTS {
            return None;
        }
        let mut bytes = MeshBytes::default();
        for _ in 0..count {
            let start = u64::from_le_bytes(take(&mut at, 8)?.try_into().ok()?);
            let len = u64::from_le_bytes(take(&mut at, 8)?.try_into().ok()?);
            let data = take(&mut at, usize::try_from(len).ok()?)?;
            let start = usize::try_from(start).ok()?;
            start.checked_add(data.len())?;
            bytes.add(start, Arc::new(data.to_vec()));
        }
        (at == file.len() && !bytes.is_empty()).then_some(bytes)
    }
}

/// Guards the entire read/merge/publish for one asset, whose file is `path`. A
/// fixed number of locks lets unrelated assets progress without keeping a lock
/// table that grows with the cache.
pub(super) fn one_writer(path: &Path) -> MutexGuard<'static, ()> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    static WRITING: [Mutex<()>; 256] = [const { Mutex::new(()) }; 256];
    let mut hash = DefaultHasher::new();
    path.file_name().hash(&mut hash);
    let lock = &WRITING[hash.finish() as usize % WRITING.len()];
    lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Byte ranges to download for `blocks` (start, length) that are not held,
/// joined when the gap between two is at most `join_gap` bytes (one request
/// instead of two, for a few bytes more), sorted by start.
pub fn ranges_to_fetch(held: &MeshBytes, blocks: &[(usize, usize)], join_gap: usize) -> Vec<(usize, usize)> {
    let mut missing: Vec<(usize, usize)> = blocks.iter().copied().filter(|b| b.1 > 0 && !held.holds(*b)).collect();
    missing.sort_unstable();
    missing.dedup();
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (start, len) in missing {
        if let Some(last) = out.last_mut() {
            let last_end = last.0 + last.1;
            if start <= last_end + join_gap {
                last.1 = (start + len).max(last_end) - last.0;
                continue;
            }
        }
        out.push((start, len));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(start: u8, len: usize) -> Arc<Vec<u8>> {
        Arc::new((0..len).map(|i| start.wrapping_add(i as u8)).collect())
    }

    #[test]
    fn only_a_short_prefix_that_saves_bytes_is_resumed() {
        let data = part(37, 65536);
        let mut bytes = MeshBytes::default();
        bytes.add(0, Arc::new(data[..8192].to_vec()));
        let block = (2048, 32000);
        assert_eq!(bytes.request(block), (8192, 34048 - 8192));
        for r in [(2048, (1 << 20) + 1), (0, 8192), (8000, 4000), (8192, 3000), (50000, 5000)] {
            assert_eq!(bytes.request(r), r);
        }
        let prefix = bytes.prefix(block).cloned().unwrap();
        let short = MeshBytes::downloaded(8193, data[8193..34048].to_vec(), Some(prefix.clone()));
        assert!(!short.holds(block));
        assert_eq!(short.section((8193, 34048 - 8193)).unwrap(), &data[8193..34048]);
        let all = MeshBytes::downloaded(8192, data[8192..34048].to_vec(), Some(prefix));
        assert!(!all.is_whole());
        assert_eq!(all.section(block), Some(&data[2048..34048]));
        bytes.merge(all);
        assert_eq!(bytes.held(), 34048);
        assert_eq!(bytes.request((30000, 8000)), (30000, 8000));
        // A different request has extended the first part already.
        let grown = bytes.continuation(block, 8192).unwrap();
        let same = MeshBytes::downloaded(8192, data[8192..34048].to_vec(), Some(grown));
        assert_eq!(same.section(block), Some(&data[2048..34048]));
        assert!(bytes.continuation(block, 2048).is_none());
        assert!(bytes.continuation(block, 33000).is_none());
        assert!(bytes.continuation(block, 34048).is_none());
        let cached = MeshBytes::decode(bytes.encode()).unwrap();
        assert_eq!(cached.section(block), Some(&data[2048..34048]));
    }

    #[test]
    fn a_block_is_read_from_the_part_that_holds_it() {
        let mut b = MeshBytes::default();
        b.add(0, part(0, 4096));
        b.add(10_000, part(16, 500));
        assert_eq!(b.section((100, 4)), Some(&[100, 101, 102, 103][..]));
        assert_eq!(b.section((10_010, 2)), Some(&[26, 27][..]));
        let block = b.block((10_010, 2)).unwrap();
        assert_eq!(block.range, 10..12);
        assert!(Arc::ptr_eq(block.part, &b.parts[1].1));
        assert!(!b.holds((usize::MAX, 1)));
        // across the end of a part, or between two: not held
        assert!(!b.holds((4000, 200)));
        assert!(!b.holds((9_999, 2)));
        assert_eq!(b.first().map(<[u8]>::len), Some(4096));
        assert!(!b.is_whole());
    }

    #[test]
    fn parts_held_by_others_are_dropped() {
        let mut b = MeshBytes::default();
        b.add(100, part(0, 10));
        b.add(105, part(0, 2));
        assert_eq!(b.parts.len(), 1);
        b.add(0, part(0, 1000));
        assert_eq!(b.parts.len(), 1);
        assert_eq!(b.held(), 1000);
    }

    /// Whatever is held and whatever is known, on a small asset: the pieces are
    /// what is held and not known, each byte once, and together they are as one
    /// had come after the other.
    #[test]
    fn what_is_not_known_comes_in_pieces_that_join_again() {
        const SIDE: usize = 24;
        let asset = part(5, SIDE);
        let mut random = 7u64;
        let mut range = || {
            let mut below = |n: usize| {
                random = random.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(0x1405_7b7e_f767_814f);
                (random >> 33) as usize % n
            };
            let start = below(SIDE);
            (start, below(SIDE - start) + 1)
        };
        let marked = |ranges: &[(usize, usize)]| {
            let mut marks = [false; SIDE];
            for &(start, len) in ranges {
                marks[start..start + len].fill(true);
            }
            marks
        };
        for turn in 0..2000 {
            let (held, known): (Vec<_>, Vec<_>) = ((0..turn % 5).map(|_| range()).collect(), (0..turn % 4).map(|_| range()).collect());
            let mut bytes = MeshBytes::default();
            for &(start, len) in &held {
                bytes.add(start, Arc::new(asset[start..start + len].to_vec()));
            }
            let pieces = bytes.beyond(known.iter().copied());
            let mut seen = [false; SIDE];
            for piece in &pieces {
                assert!(!piece.as_ref().is_empty());
                assert_eq!(piece.as_ref(), &asset[piece.start..][..piece.as_ref().len()]);
                for mark in &mut seen[piece.start..][..piece.as_ref().len()] {
                    assert!(!std::mem::replace(mark, true), "twice the same byte");
                }
            }
            let (all, before) = (marked(&held), marked(&known));
            let new: Vec<_> = all.iter().zip(before).map(|(&held, known)| held && !known).collect();
            assert_eq!(seen[..], new[..], "{held:?}, {known:?}");
            // with what was known, in one part wherever there is no hole
            let slices = pieces.iter().map(|piece| (piece.start, piece.as_ref()));
            let joined = MeshBytes::joined(
                slices
                    .chain(known.iter().map(|&(start, len)| (start, &asset[start..start + len])))
                    .collect(),
            );
            for start in 0..SIDE {
                for end in start + 1..=SIDE {
                    let there = (start..end).all(|at| all[at] || before[at]);
                    let block = joined.section((start, end - start));
                    assert_eq!(block, there.then(|| &asset[start..end]), "{held:?}, {known:?}");
                }
            }
        }
        let whole = MeshBytes::whole(asset.clone()).beyond([]);
        assert!(whole.len() == 1 && Arc::ptr_eq(&whole[0].part, &asset));
    }

    #[test]
    fn the_cache_file_keeps_the_parts_or_the_whole_asset() {
        let mut b = MeshBytes::default();
        b.add(0, part(0, 300));
        b.add(5000, part(7, 40));
        let back = MeshBytes::decode(b.encode()).expect("parts");
        assert_eq!(back.section((5010, 3)), b.section((5010, 3)));
        assert_eq!(back.first(), b.first());
        // a whole asset is written as it is, and read back as one
        let whole = MeshBytes::whole(part(0x7b, 64));
        assert_eq!(whole.encode(), *part(0x7b, 64));
        assert!(MeshBytes::decode(whole.encode()).expect("whole").is_whole());
        // damaged: cut, or too many parts
        let mut cut = b.encode();
        cut.truncate(cut.len() - 1);
        assert!(MeshBytes::decode(cut).is_none());
        let mut many = b"AMSH\x01".to_vec();
        many.extend_from_slice(&1000u32.to_le_bytes());
        assert!(MeshBytes::decode(many).is_none());
        assert!(MeshBytes::decode(Vec::new()).is_none());
    }

    /// A cache file is never replaced by less: a whole asset stays whole
    /// when a few blocks of it are written after a read of it that failed,
    /// and blocks written first are kept when an earlier write, with fewer
    /// of them, lands after.
    #[test]
    fn a_cache_write_never_replaces_more_with_less() {
        let dir = std::env::temp_dir().join(format!("aurora-mesh-save-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("asset.mesh");
        let read = || MeshBytes::decode(crate::cache::read(&path).expect("file")).expect("cache file");

        // a whole asset on disk, then a few of its blocks
        let whole = part(0, 6000);
        MeshBytes::whole(whole.clone()).save(&path).expect("whole");
        let mut blocks = MeshBytes::default();
        blocks.add(0, Arc::new(whole[..300].to_vec()));
        blocks.add(5000, Arc::new(whole[5000..5040].to_vec()));
        blocks.save(&path).expect("blocks");
        let back = read();
        assert!(back.is_whole(), "the whole asset was replaced by blocks");
        assert_eq!(back.held(), 6000);

        // parts: the later write (more) first, the earlier one (less) after
        std::fs::remove_file(&path).expect("remove");
        let mut later = MeshBytes::default();
        later.add(0, part(0, 300));
        later.add(5000, part(7, 40));
        let mut earlier = MeshBytes::default();
        earlier.add(0, part(0, 300));
        later.save(&path).expect("later");
        earlier.save(&path).expect("earlier");
        assert!(read().holds((5000, 40)), "the earlier write dropped a block");
        // and a block not held yet is added to the file
        let mut other = MeshBytes::default();
        other.add(9000, part(3, 10));
        other.save(&path).expect("other");
        let back = read();
        assert!(back.holds((9000, 10)) && back.holds((5000, 40)) && back.holds((0, 300)));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_cache_writes_keep_disjoint_parts_of_one_mesh() {
        let dir = std::env::temp_dir().join(format!("aurora-mesh-merge-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("asset.mesh");
        let barrier = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            for i in 0..4 {
                let mut bytes = MeshBytes::default();
                bytes.add(i * 500, part(i as u8, 64));
                let (barrier, path) = (&barrier, &path);
                scope.spawn(move || {
                    barrier.wait();
                    bytes.save(path).unwrap();
                });
            }
        });
        let back = MeshBytes::decode(crate::cache::read(&path).unwrap()).unwrap();
        for i in 0..4 {
            assert_eq!(back.section((i * 500, 64)).unwrap(), part(i as u8, 64).as_slice());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_blocks_are_joined_when_close() {
        let mut held = MeshBytes::default();
        held.add(0, part(0, 4096));
        // skin inside the header's reply; two blocks 1 KB apart; one far
        let blocks = [(3000, 500), (10_000, 2000), (13_000, 100), (50_000, 10), (10_000, 2000)];
        assert_eq!(ranges_to_fetch(&held, &blocks, 4096), [(10_000, 3100), (50_000, 10)]);
        assert_eq!(ranges_to_fetch(&held, &blocks, 0), [(10_000, 2000), (13_000, 100), (50_000, 10)]);
    }
}
