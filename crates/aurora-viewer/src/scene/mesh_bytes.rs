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
//! holes.
//!
//! A large part has memory of its own, outside the allocator (`block.rs`).

mod block;

use std::io::{ErrorKind, Read};
use std::path::Path;
use std::sync::{Arc, Mutex};

use aurora_assets::{AssetError, MeshFace};

pub use block::Block;

const MAGIC: &[u8; 4] = b"AMSH";
const VERSION: u8 = 1;
/// A cache file is not believed past this many parts.
const MOST_PARTS: usize = 64;

/// Parts of a mesh asset, by their start in the asset.
#[derive(Clone, Debug, Default)]
pub struct MeshBytes {
    parts: Vec<(usize, Arc<Block>)>,
    /// The whole asset is held (downloaded or read in one piece).
    whole: bool,
}

/// A block and the reply that holds it. Keeping the reply identifiable
/// lets the LOD reader reuse bytes when a second job needs the same block.
pub(super) struct MeshBlock<'a> {
    part: &'a Arc<Block>,
    range: std::ops::Range<usize>,
}

impl MeshBlock<'_> {
    pub(super) fn small(&self) -> bool {
        self.range.len() <= 64 * 1024
    }

    pub(super) fn decode_each(&self, each: &mut dyn FnMut(&MeshFace)) -> Result<Option<Vec<MeshFace>>, AssetError> {
        aurora_assets::mesh::decode_mesh_lod_each(self.part, self.range.clone(), 128 * 1024, each)
    }

    pub(super) fn decode_lod(&self) -> Result<Vec<MeshFace>, AssetError> {
        aurora_assets::mesh::decode_mesh_lod_part(self.part, self.range.clone())
    }
}

impl MeshBytes {
    /// A whole asset the caller holds too.
    pub fn whole(data: Arc<Vec<u8>>) -> Self {
        Self::whole_block(Block::shared(data))
    }

    fn whole_block(data: Block) -> Self {
        MeshBytes {
            parts: vec![(0, Arc::new(data))],
            whole: true,
        }
    }

    /// A whole asset, as downloaded.
    pub(super) fn whole_reply(data: Vec<u8>) -> Self {
        Self::whole_block(Block::from_reply(data))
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

    /// A queued snapshot keeps the underlying allocations alive, even
    /// after the scene has released its own copies of the shared parts.
    pub(super) fn capacity(&self) -> usize {
        self.parts.iter().fold(0usize, |total, (_, bytes)| {
            total.saturating_add(bytes.capacity()).saturating_add(64)
        })
    }

    /// The parts held, each as `(start, len)`.
    pub fn ranges(&self) -> Vec<(usize, usize)> {
        self.parts.iter().map(|(start, p)| (*start, p.len())).collect()
    }

    /// Keep a part: one that another holds already is dropped, those it
    /// holds go.
    pub fn add_block(&mut self, start: usize, data: Arc<Block>) {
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

    #[cfg(test)]
    pub fn add(&mut self, start: usize, data: Arc<Vec<u8>>) {
        self.add_block(start, Arc::new(Block::shared(data)));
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
    pub(super) fn prefix(&self, (start, len): (usize, usize)) -> Option<&Arc<Block>> {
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
    pub(super) fn continuation(&self, (start, len): (usize, usize), offset: usize) -> Option<Arc<Block>> {
        let (at, first) = self.parts.first()?;
        (*at == 0 && start < offset && offset < start.checked_add(len)? && offset <= 32 << 10 && offset <= first.len())
            .then(|| first.clone())
    }

    pub(super) fn downloaded(offset: usize, data: Vec<u8>, prefix: Option<Arc<Block>>) -> Self {
        let mut bytes = Self::default();
        // (without the memory to join them the reply is kept as it came,
        // and the block asked for again)
        let joined = prefix.as_ref().and_then(|first| first.get(..offset)).and_then(|prefix| {
            Block::filled(prefix.len() + data.len(), |out| {
                let (start, rest) = out.split_at_mut(prefix.len());
                start.copy_from_slice(prefix);
                rest.copy_from_slice(&data);
                Ok(())
            })
            .ok()
        });
        match joined {
            Some(joined) => bytes.add_block(0, Arc::new(joined)),
            None => bytes.add_block(offset, Arc::new(Block::from_reply(data))),
        }
        bytes
    }

    pub fn holds(&self, range: (usize, usize)) -> bool {
        self.section(range).is_some()
    }

    pub fn into_parts(self) -> Vec<(usize, Arc<Block>)> {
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
            self.add_block(start, data);
        }
    }

    /// Write what is held to the cache file at `path`, with what the file
    /// already holds: a file is never replaced by less (a whole asset by a
    /// few blocks, after a read of it that failed; or the blocks of a later
    /// write by those of an earlier one finishing after it, the writes being
    /// jobs). Nothing is written when the file already holds it all, or
    /// when there is no memory to read what it holds.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        // Guard the entire read/merge/publish for one asset. A fixed
        // number of locks lets unrelated files progress without keeping
        // a lock table that grows with the cache.
        use std::hash::{DefaultHasher, Hash, Hasher};
        static WRITING: [Mutex<()>; 256] = [const { Mutex::new(()) }; 256];
        let mut hash = DefaultHasher::new();
        path.file_name().hash(&mut hash);
        let lock = &WRITING[hash.finish() as usize % WRITING.len()];
        let _one = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        // (closed at once: Windows does not replace a file that is open)
        self.save_over(path, MeshBytes::open(path).map(|(held, _)| held))
    }

    /// `save`, with what reading the file at `path` gave.
    fn save_over(&self, path: &Path, held: std::io::Result<Self>) -> std::io::Result<()> {
        let mut held = match held {
            Ok(held) => held,
            // The file may be good, and hold more.
            Err(e) if e.kind() == ErrorKind::OutOfMemory => return Err(e),
            // Missing or damaged.
            Err(_) => return self.write(path),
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
        self.parts.first().filter(|(s, _)| *s == 0).map(|(_, p)| &***p)
    }

    /// The cache file of what is held.
    pub fn encode(&self) -> Vec<u8> {
        if self.whole
            && let Some((0, data)) = self.parts.first()
        {
            return data.to_vec();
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

    /// The cache file at `path`, marked as used. None when it is missing or
    /// damaged, or there is no memory for it.
    pub(super) fn read(path: &Path) -> Option<Self> {
        let (bytes, file) = Self::open(path).ok()?;
        crate::cache::touch_reader(file);
        Some(bytes)
    }

    fn open(path: &Path) -> std::io::Result<(Self, aurora_assets::sealed::Reader<std::fs::File>)> {
        let mut file = crate::cache::reader(path)?;
        let len = usize::try_from(file.len()).map_err(|_| ErrorKind::InvalidData)?;
        let bytes = Self::read_from(&mut file, len)?;
        crate::disk_io::read(crate::disk_io::Origin::Meshes, len);
        Ok((bytes, file))
    }

    /// What a cache file of `len` bytes holds: its parts, or a whole asset
    /// (any file without the magic, as written before parts were kept), each
    /// read to where it stays. An error when the file is damaged, or
    /// `OutOfMemory`.
    fn read_from(file: &mut impl Read, len: usize) -> std::io::Result<Self> {
        let damaged = || std::io::Error::from(ErrorKind::InvalidData);
        let mut magic = [0; MAGIC.len()];
        let start = len.min(magic.len());
        file.read_exact(&mut magic[..start])?;
        if magic != *MAGIC {
            if len == 0 {
                return Err(damaged());
            }
            let asset = Block::filled(len, |out| {
                let (first, rest) = out.split_at_mut(start);
                first.copy_from_slice(&magic[..start]);
                file.read_exact(rest)
            });
            return asset.map(MeshBytes::whole_block);
        }
        let mut left = len - start;
        if number(file, &mut left)? != [VERSION] {
            return Err(damaged());
        }
        let count = u32::from_le_bytes(number(file, &mut left)?) as usize;
        if count > MOST_PARTS {
            return Err(damaged());
        }
        let mut bytes = MeshBytes::default();
        for _ in 0..count {
            let start = usize::try_from(u64::from_le_bytes(number(file, &mut left)?)).map_err(|_| damaged())?;
            let len = usize::try_from(u64::from_le_bytes(number(file, &mut left)?)).map_err(|_| damaged())?;
            // (no memory for more than the file can have)
            left = left.checked_sub(len).ok_or_else(damaged)?;
            start.checked_add(len).ok_or_else(damaged)?;
            let part = Block::filled(len, |out| file.read_exact(out))?;
            bytes.add_block(start, Arc::new(part));
        }
        if left != 0 || bytes.is_empty() {
            return Err(damaged());
        }
        Ok(bytes)
    }

    #[cfg(test)]
    pub fn decode(file: Vec<u8>) -> Option<Self> {
        Self::read_from(&mut file.as_slice(), file.len()).ok()
    }
}

/// The next `N` bytes of a cache file with `left` to read.
fn number<const N: usize>(file: &mut impl Read, left: &mut usize) -> std::io::Result<[u8; N]> {
    *left = left.checked_sub(N).ok_or(ErrorKind::InvalidData)?;
    let mut bytes = [0; N];
    file.read_exact(&mut bytes)?;
    Ok(bytes)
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

    /// The large parts, on their own pages, are written and read back as the
    /// small ones: whole, and as parts with a prefix joined to its
    /// continuation.
    #[test]
    fn parts_of_every_size_come_back_from_the_cache_file() {
        let dir = std::env::temp_dir().join(format!("aurora-mesh-sizes-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        let asset = part(5, 300_000);
        // (a chunk of a sealed file is 64 KB)
        for (i, len) in [1, 3, 4, 5, 65_535, 65_536, 65_537, 300_000].into_iter().enumerate() {
            let path = dir.join(format!("whole{i}.mesh"));
            MeshBytes::whole_reply(asset[..len].to_vec()).save(&path).expect("save");
            let back = MeshBytes::read(&path).expect("whole");
            assert!(back.is_whole() && back.first() == Some(&asset[..len]), "{len} bytes");
        }
        let path = dir.join("parts.mesh");
        let prefix = MeshBytes::downloaded(0, asset[..8192].to_vec(), None);
        let joined = MeshBytes::downloaded(8192, asset[8192..100_000].to_vec(), prefix.prefix((4096, 95_904)).cloned());
        assert_eq!(joined.ranges(), [(0, 100_000)]);
        joined.save(&path).expect("save");
        MeshBytes::downloaded(200_000, asset[200_000..].to_vec(), None)
            .save(&path)
            .expect("save");
        let back = MeshBytes::read(&path).expect("parts");
        assert_eq!(back.ranges(), [(0, 100_000), (200_000, 100_000)]);
        for (start, len) in back.ranges() {
            assert!(back.section((start, len)) == Some(&asset[start..start + len]));
        }
        assert!(MeshBytes::read(&dir.join("missing.mesh")).is_none());
        std::fs::remove_dir_all(&dir).expect("remove");
    }

    /// A part said to be longer than its file takes no memory; one cut short
    /// is no part.
    #[test]
    fn a_part_longer_than_its_file_is_refused() {
        let file = |len: u64, held: usize| {
            let mut file = b"AMSH\x01".to_vec();
            file.extend_from_slice(&1u32.to_le_bytes());
            file.extend_from_slice(&0u64.to_le_bytes());
            file.extend_from_slice(&len.to_le_bytes());
            file.extend(std::iter::repeat_n(7, held));
            file
        };
        assert_eq!(MeshBytes::decode(file(100_000, 100_000)).expect("a good file").held(), 100_000);
        for (len, held) in [(u64::MAX, 100), (1 << 62, 100), (100_001, 100_000), (100_000, 100_001)] {
            assert!(MeshBytes::decode(file(len, held)).is_none(), "{len} in {held}");
        }
        // the file ends before the length its reader gives
        let good = file(100_000, 100_000);
        assert!(MeshBytes::read_from(&mut &good[..good.len() - 1], good.len()).is_err());
    }

    /// With no memory to read a file, nothing is known of it: it stays as it
    /// is. A damaged one is written anew.
    #[test]
    fn a_file_there_is_no_memory_to_read_is_not_replaced() {
        // (longer than any memory: a whole asset's file)
        let refused = MeshBytes::read_from(&mut [1u8; 8].as_slice(), isize::MAX as usize);
        let refused = refused.expect_err("no memory can be this long");
        assert_eq!(refused.kind(), ErrorKind::OutOfMemory);

        let dir = std::env::temp_dir().join(format!("aurora-mesh-memory-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("asset.mesh");
        let whole = part(0, 6000);
        MeshBytes::whole(whole.clone()).save(&path).expect("whole");
        let mut block = MeshBytes::default();
        block.add(0, Arc::new(whole[..300].to_vec()));
        let error = block.save_over(&path, Err(refused)).expect_err("nothing written");
        assert_eq!(error.kind(), ErrorKind::OutOfMemory);
        assert!(MeshBytes::read(&path).expect("the file").is_whole(), "replaced by less");
        block.save_over(&path, Err(ErrorKind::InvalidData.into())).expect("written");
        assert_eq!(MeshBytes::read(&path).expect("the file").held(), 300);
        std::fs::remove_dir_all(&dir).expect("remove");
    }
}
