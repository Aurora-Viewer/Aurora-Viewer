//! Streaming uploads without the copy on the main thread.
//!
//! `Queue::write_texture` / `write_buffer` copy the data into a staging
//! buffer they create for the call, under the queue's lock, on the calling
//! thread: for a busy region's textures that was ~9 GB/s of memcpy on the
//! main thread (24 MB, the old per-frame cap, took 2.5–6 ms, plus a
//! staging buffer per mip level).
//!
//! Here the background jobs that decode textures and build geometry write
//! the data themselves into staging memory that stays mapped
//! ([`StagingPool::stage`]); the main thread only records the GPU copies
//! into one upload encoder ([`UploadQueue`]), submitted on its own just
//! before the frame, whose passes sample the new texels
//! (device_lost.rs `submit_frame`).
//!
//! That memory is one buffer in the memory of the PC on Vulkan
//! (host_pool.rs): a region can be copied as soon as it is written, and its
//! place is free again once the GPU is through with the frame that copied it.
//! Elsewhere, and where the driver refuses it, a few chunks that wgpu maps,
//! each recycled as a whole (chunk_pool.rs).
//!
//! The submit is the render thread's (render_thread.rs): the main thread
//! hands the frame's encoder over with the regions, or the chunks, that hold
//! nothing more to copy ([`UploadQueue::take_frame`]); they come back only
//! after that frame is submitted ([`FrameUploads::after_submit`]), never
//! while a recorded copy still reads them.
//!
//! All of it is made with the renderer, on the main thread: a job never
//! allocates GPU memory (wgpu's allocator lock held by a job creating a
//! chunk made a page creation on the main thread wait 35 ms). When it is all
//! in use, a job waits for some to come back (100 ms at most, or a second
//! where the frames are slow); after that, or for data larger than the largest
//! region, [`StagingPool::stage`] returns None and the caller keeps its data
//! for a `write_*` by the main thread, within its time budget.

use crate::chunk_pool::{ChunkPool, Emptied, InChunk};
use crate::host_memory;
use crate::host_pool::{Held, HostPool, Leaving, Region, Use};
use crate::types::{SkinVertex, Vertex};
use crate::writes::GpuWrites;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::time::Duration;

pub use crate::chunk_pool::PoolSize;

/// When all the memory is in use, a job waits for some to come back (it does
/// within a few frames: this long, or more when they are slow,
/// `host_pool::patience`) before keeping its data for a main-thread
/// write: under a burst (thousands of textures decoded at once) the jobs
/// follow the pace of the GPU copies instead of leaving their memcpy to
/// the main thread. The wait ends by itself when nothing is being drawn.
pub(crate) const STAGE_WAIT: Duration = Duration::from_millis(100);
/// Nobody waits for a pool in which nothing has moved for this long: its
/// device was lost, what it holds waits for video memory, or no frame is drawn
/// any more. Else every job of a long queue waits in turn, and all the workers
/// are held for a minute.
pub(crate) const STAGE_STILL: Duration = Duration::from_secs(1);
/// Offsets of the regions (and rows of texture levels) are aligned to this:
/// wgpu's `COPY_BYTES_PER_ROW_ALIGNMENT`, also enough for buffer copies.
pub const STAGING_ALIGN: u64 = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as u64;

fn align(v: u64) -> u64 {
    v.div_ceil(STAGING_ALIGN) * STAGING_ALIGN
}

/// The staging memory in the memory of the PC: a 64th of what its driver gives
/// to the GPU, between these two. A full 2048² RGBA chain (22 MB) takes a third
/// of the smallest.
const HOST_BYTES: std::ops::RangeInclusive<u64> = 64 << 20..=256 << 20;

/// How much of the `available` memory of the PC the staging takes; `asked`:
/// `AURORA_STAGING_MB`, in MB. None: the chunks instead.
fn host_bytes(available: u64, asked: Option<&str>) -> Option<u64> {
    let bytes = match asked.and_then(|mb| mb.trim().parse::<u64>().ok()) {
        Some(0) => return None,
        Some(mb) => mb.clamp(16, 2048) << 20,
        None => (available / 64).clamp(*HOST_BYTES.start(), *HOST_BYTES.end()),
    };
    Some(bytes >> 20 << 20)
}

/// Staging memory shared by the background jobs and the renderer.
pub struct StagingPool {
    skin_slots: Option<crate::SkinSlotWeights>,
    /// Unique to the pool: data a job staged before the GPU device was lost
    /// belongs to the old device's pool and is never copied with the new one
    /// (`Staged::is_from`, the viewer's GPU recovery).
    id: u64,
    memory: Memory,
    /// The chunks that the card is given where there is no other memory.
    size: PoolSize,
}

enum Memory {
    Host(Arc<HostPool>),
    Chunks(ChunkPool),
}

/// A region written in the staging memory. Its place is not used again before
/// it is dropped, and the frame that follows is through the GPU.
pub struct Staged {
    place: Place,
    size: u64,
    pool: u64,
}

enum Place {
    Host(Held),
    Chunk(InChunk),
}

impl Staged {
    pub fn size(&self) -> u64 {
        self.size
    }

    /// Staged in `pool`: false for data of a pool made for a device since
    /// lost.
    pub fn is_from(&self, pool: &StagingPool) -> bool {
        self.pool == pool.id
    }

    /// The data can be copied: from the start in the memory of the PC, once
    /// its chunk is closed in the other.
    pub fn ready(&self) -> bool {
        match &self.place {
            Place::Host(_) => true,
            Place::Chunk(part) => part.ready(),
        }
    }

    fn buffer(&self) -> &wgpu::Buffer {
        match &self.place {
            Place::Host(held) => held.buffer(),
            Place::Chunk(part) => part.buffer(),
        }
    }

    /// Where it begins in the buffer.
    fn offset(&self) -> u64 {
        match &self.place {
            Place::Host(held) => held.offset(),
            Place::Chunk(part) => part.offset(),
        }
    }

    /// Its parts, that follow each other, of `sizes` bytes (each a multiple of
    /// [`STAGING_ALIGN`]), held one by one from now on.
    fn split(self, sizes: &[u64]) -> Vec<Staged> {
        assert_eq!(sizes.iter().sum::<u64>(), self.size);
        let places: Vec<Place> = match self.place {
            Place::Host(held) => held.split(sizes).into_iter().map(Place::Host).collect(),
            Place::Chunk(part) => part.split(sizes).into_iter().map(Place::Chunk).collect(),
        };
        let pool = self.pool;
        let part = |(place, &size)| Staged { place, size, pool };
        places.into_iter().zip(sizes).map(part).collect()
    }
}

impl std::fmt::Debug for Staged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Staged({} bytes at {})", self.size, self.offset())
    }
}

impl StagingPool {
    fn with(memory: Memory, size: PoolSize) -> Arc<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        Arc::new(StagingPool {
            skin_slots: None,
            id,
            memory,
            size,
        })
    }

    pub fn skin_slot_weights(&self) -> Option<&crate::SkinSlotWeights> {
        self.skin_slots.as_ref()
    }

    /// Bytes that textures can take now without waiting, in one region or, where
    /// the memory is in chunks, in several.
    pub fn room(&self) -> u64 {
        match &self.memory {
            Memory::Host(pool) => pool.room(Use::Texture),
            Memory::Chunks(pool) => pool.room(),
        }
    }

    /// The most that one upload should take when its producer can choose: it
    /// selects a fitting mip chain before writing, without a frame-thread
    /// fallback memcpy. No more than a chunk of the card's own, even where a
    /// region can be larger ([`Self::largest_region_bytes`]): with little
    /// video memory, a 2048² picture made on this PC (a bake, the painted
    /// terrain) takes four times the memory and the work of a 1024² one.
    pub fn max_region_bytes(&self) -> u64 {
        self.size.most_asked(self.largest_region_bytes())
    }

    /// The largest region that can be staged.
    pub fn largest_region_bytes(&self) -> u64 {
        match &self.memory {
            Memory::Host(pool) => pool.largest(),
            Memory::Chunks(pool) => pool.largest(),
        }
    }

    /// The largest mesh written in one region ([`StagedMesh::together`]).
    fn largest_batch(&self) -> u64 {
        match &self.memory {
            Memory::Host(pool) => pool.largest_batch(),
            Memory::Chunks(pool) => pool.largest_batch(),
        }
    }

    /// Staging memory of the pool (bytes).
    pub fn bytes(&self) -> u64 {
        match &self.memory {
            Memory::Host(pool) => pool.bytes(),
            Memory::Chunks(pool) => pool.bytes(),
        }
    }

    /// As if nothing had moved in it for that much longer.
    #[cfg(test)]
    fn age(&self, by: Duration) {
        match &self.memory {
            Memory::Host(pool) => pool.age(by),
            Memory::Chunks(pool) => pool.age(by),
        }
    }

    /// Where it lies, for the log.
    pub fn place(&self) -> &'static str {
        match &self.memory {
            Memory::Host(_) => "the memory of the PC",
            Memory::Chunks(_) => "chunks that wgpu maps",
        }
    }

    /// Reserve `size` bytes, write them with `fill` (from any thread) and
    /// return the region. Waits for a few frames ([`STAGE_WAIT`]) for memory when
    /// all of it is in use, and not at all when nothing has moved for a while
    /// ([`STAGE_STILL`]); None after that or when `size` is more than
    /// [`Self::largest_region_bytes`] (the caller then keeps its data for a
    /// main-thread write).
    pub fn stage(&self, size: u64, fill: impl FnOnce(&mut wgpu::WriteOnly<'_, [u8]>)) -> Option<Staged> {
        self.stage_as(Use::Texture, size, fill)
    }

    fn stage_as(&self, of: Use, size: u64, fill: impl FnOnce(&mut wgpu::WriteOnly<'_, [u8]>)) -> Option<Staged> {
        let size = align(size.max(4));
        let place = match &self.memory {
            Memory::Host(pool) => Place::Host(pool.stage(of, size, fill)?),
            Memory::Chunks(pool) => Place::Chunk(pool.stage(size, fill)?),
        };
        Some(self.staged(place, size))
    }

    /// [`stage`](Self::stage) without waiting. Returns None at once when a
    /// job is in the way or there is no room. The caller can then use a
    /// direct write.
    pub fn try_stage(&self, size: u64, fill: impl FnOnce(&mut wgpu::WriteOnly<'_, [u8]>)) -> Option<Staged> {
        let size = align(size.max(4));
        let place = match &self.memory {
            Memory::Host(pool) => Place::Host(pool.try_stage(Use::Texture, size, fill)?),
            Memory::Chunks(pool) => Place::Chunk(pool.try_stage(size, fill)?),
        };
        Some(self.staged(place, size))
    }

    fn staged(&self, place: Place, size: u64) -> Staged {
        Staged {
            place,
            size,
            pool: self.id,
        }
    }
}

/// Texel format of a texture page and of a staged mip chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TexelFormat {
    /// Tightly packed RGBA8.
    Rgba8,
    /// BC7 blocks of 4×4 texels, 16 bytes each, row by row (a level that is
    /// not a multiple of 4 has its last blocks padded). A quarter of RGBA8
    /// in video memory.
    Bc7,
}

impl TexelFormat {
    pub fn wgpu(self) -> wgpu::TextureFormat {
        match self {
            TexelFormat::Rgba8 => wgpu::TextureFormat::Rgba8Unorm,
            TexelFormat::Bc7 => wgpu::TextureFormat::Bc7RgbaUnorm,
        }
    }

    /// Bytes of one row of data of a level `width` texels wide.
    pub fn row_bytes(self, width: u32) -> u32 {
        match self {
            TexelFormat::Rgba8 => width * 4,
            TexelFormat::Bc7 => width.div_ceil(4) * 16,
        }
    }

    /// Rows of data of a level `height` texels high.
    pub fn rows(self, height: u32) -> u32 {
        match self {
            TexelFormat::Rgba8 => height,
            TexelFormat::Bc7 => height.div_ceil(4),
        }
    }

    pub fn level_bytes(self, width: u32, height: u32) -> u64 {
        self.row_bytes(width) as u64 * self.rows(height) as u64
    }

    /// Extent of the copy that fills a level: whole blocks, so the physical
    /// size of a level smaller than, or not a multiple of, a block.
    pub fn copy_extent(self, width: u32, height: u32) -> (u32, u32) {
        match self {
            TexelFormat::Rgba8 => (width, height),
            TexelFormat::Bc7 => (width.next_multiple_of(4), height.next_multiple_of(4)),
        }
    }

    /// Level-0 size this format can hold (BC7: whole blocks).
    pub fn fits(self, width: u32, height: u32) -> bool {
        match self {
            TexelFormat::Rgba8 => true,
            TexelFormat::Bc7 => width.is_multiple_of(4) && height.is_multiple_of(4),
        }
    }
}

/// Layout of a mip chain in staging memory: rows padded to
/// [`STAGING_ALIGN`], each level at an aligned offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StagedLevel {
    pub width: u32,
    pub height: u32,
    pub offset: u64,
    pub bytes_per_row: u32,
}

/// Levels of `dims` in `format` and the total size.
pub fn level_layout(format: TexelFormat, dims: impl IntoIterator<Item = (u32, u32)>) -> (Vec<StagedLevel>, u64) {
    let mut offset = 0;
    let levels = dims
        .into_iter()
        .map(|(width, height)| {
            let bytes_per_row = align(format.row_bytes(width) as u64) as u32;
            let l = StagedLevel {
                width,
                height,
                offset,
                bytes_per_row,
            };
            offset += align(bytes_per_row as u64 * format.rows(height) as u64);
            l
        })
        .collect();
    (levels, offset)
}

/// Write tightly packed levels of `format` into `dst` at their staged layout.
pub fn write_levels(dst: &mut wgpu::WriteOnly<'_, [u8]>, format: TexelFormat, levels: &[StagedLevel], data: &[&[u8]]) {
    write_level_rows(dst, format, levels, data.iter().copied());
}

fn write_level_rows<'a>(
    dst: &mut wgpu::WriteOnly<'_, [u8]>,
    format: TexelFormat,
    levels: &[StagedLevel],
    data: impl Iterator<Item = &'a [u8]>,
) {
    for (l, src) in levels.iter().zip(data) {
        l.write_rows(dst, format, 0, &src[..format.level_bytes(l.width, l.height) as usize]);
    }
}

impl StagedLevel {
    /// Writes `rows` of it, tightly packed in `format`, from the row `first`.
    pub fn write_rows(&self, dst: &mut wgpu::WriteOnly<'_, [u8]>, format: TexelFormat, first: usize, rows: &[u8]) {
        let row = format.row_bytes(self.width) as usize;
        let step = self.bytes_per_row as usize;
        let start = self.offset as usize + first * step;
        if row == step {
            dst.slice(start..start + rows.len()).copy_from_slice(rows);
            return;
        }
        for (y, data) in rows.chunks_exact(row).enumerate() {
            let at = start + y * step;
            dst.slice(at..at + row).copy_from_slice(data);
        }
    }
}

/// A mip chain staged by a background job, ready to be copied into a
/// texture layer ([`crate::Renderer::replace_texture_staged`]).
#[derive(Debug)]
pub struct StagedTexture {
    pub format: TexelFormat,
    pub levels: Vec<StagedLevel>,
    pub data: Staged,
}

impl StagedTexture {
    /// Stage tightly packed RGBA8 levels (level 0 first); None when the pool
    /// is full.
    pub fn new(pool: &StagingPool, mips: &[(u32, u32, &[u8])]) -> Option<Self> {
        Self::with_format(pool, TexelFormat::Rgba8, mips)
    }

    /// Stage tightly packed levels of `format` (level 0 first, sizes in
    /// texels); None when the pool is full or the data does not fit the sizes.
    pub fn with_format(pool: &StagingPool, format: TexelFormat, mips: &[(u32, u32, impl AsRef<[u8]>)]) -> Option<Self> {
        Self::staged(pool, format, mips, true)
    }

    /// [`new`](Self::new) without waiting for the pool
    /// ([`StagingPool::try_stage`]).
    pub fn try_new(pool: &StagingPool, mips: &[(u32, u32, impl AsRef<[u8]>)]) -> Option<Self> {
        Self::staged(pool, TexelFormat::Rgba8, mips, false)
    }

    fn staged(pool: &StagingPool, format: TexelFormat, mips: &[(u32, u32, impl AsRef<[u8]>)], wait: bool) -> Option<Self> {
        let usable = mips.iter().all(|(w, h, d)| d.as_ref().len() as u64 >= format.level_bytes(*w, *h));
        if mips.is_empty() || !usable || !format.fits(mips[0].0, mips[0].1) {
            return None;
        }
        let (levels, size) = level_layout(format, mips.iter().map(|m| (m.0, m.1)));
        let data = mips.iter().map(|m| m.2.as_ref());
        let fill = |dst: &mut wgpu::WriteOnly<'_, [u8]>| write_level_rows(dst, format, &levels, data);
        let staged = if wait { pool.stage(size, fill) } else { pool.try_stage(size, fill) }?;
        Some(StagedTexture {
            format,
            levels,
            data: staged,
        })
    }

    /// Levels of `format`, level 0 first, of these `sizes` in texels, that
    /// `fill` writes itself ([`StagedLevel::write_rows`]). None when the pool
    /// is full, or when `fill` gives up (false).
    pub fn filled(
        pool: &StagingPool,
        format: TexelFormat,
        sizes: &[(u32, u32)],
        fill: impl FnOnce(&[StagedLevel], &mut wgpu::WriteOnly<'_, [u8]>) -> bool,
    ) -> Option<Self> {
        let &(width, height) = sizes.first()?;
        if !format.fits(width, height) {
            return None;
        }
        let (levels, size) = level_layout(format, sizes.iter().copied());
        let mut whole = false;
        let data = pool.stage(size, |dst| whole = fill(&levels, dst))?;
        whole.then_some(StagedTexture { format, levels, data })
    }

    pub fn bytes(&self) -> u64 {
        self.levels.iter().map(|l| self.format.level_bytes(l.width, l.height)).sum()
    }
}

/// A mesh staged by a background job: its vertices, its skin stream when
/// rigged, and its u16 indices padded to an even count (as the arena
/// allocates them), ready for [`crate::Renderer::upload_mesh_staged`].
#[derive(Debug)]
pub struct StagedMesh {
    pub vertex_count: u32,
    pub index_count: u32,
    pub skinned: bool,
    pub data: Staged,
}

/// The three byte streams of one face. The arena expects an even
/// index count, with a repeated final index when padding is needed.
struct MeshStreams<'a> {
    vertices: &'a [u8],
    skin: &'a [u8],
    indices: &'a [u8],
    vertex_count: u32,
    index_count: u32,
}

impl<'a> MeshStreams<'a> {
    fn new(vertices: &'a [Vertex], skin: Option<&'a [SkinVertex]>, indices: &'a [u16]) -> Option<Self> {
        if vertices.is_empty() || indices.is_empty() || vertices.len() > u32::MAX as usize / 2 {
            return None;
        }
        let skin = skin.filter(|s| s.len() == vertices.len()).unwrap_or_default();
        Some(Self {
            vertices: bytemuck::cast_slice(vertices),
            skin: bytemuck::cast_slice(skin),
            indices: bytemuck::cast_slice(indices),
            vertex_count: vertices.len() as u32,
            index_count: u32::try_from(indices.len()).ok()?,
        })
    }

    fn size(&self) -> u64 {
        (self.vertices.len() + self.skin.len() + self.indices.len().next_multiple_of(4)) as u64
    }

    fn write(&self, dst: &mut wgpu::WriteOnly<'_, [u8]>) {
        let v = self.vertices.len();
        let at = v + self.skin.len();
        let len = self.indices.len();
        dst.slice(..v).copy_from_slice(self.vertices);
        dst.slice(v..at).copy_from_slice(self.skin);
        dst.slice(at..at + len).copy_from_slice(self.indices);
        if self.index_count % 2 == 1 {
            dst.slice(at + len..at + len + 2).copy_from_slice(&self.indices[len - 2..]);
        }
    }

    fn staged(&self, data: Staged) -> StagedMesh {
        StagedMesh {
            vertex_count: self.vertex_count,
            index_count: self.index_count,
            skinned: !self.skin.is_empty(),
            data,
        }
    }
}

impl StagedMesh {
    /// Stage a mesh; None when the pool is full or the mesh is empty (the
    /// caller keeps its data for upload_mesh).
    pub fn new(pool: &StagingPool, vertices: &[Vertex], skin: Option<&[SkinVertex]>, indices: &[u16]) -> Option<Self> {
        let streams = MeshStreams::new(vertices, skin, indices)?;
        let data = pool.stage_as(Use::Mesh, streams.size(), |dst| streams.write(dst))?;
        Some(streams.staged(data))
    }

    /// Writes all the faces of a mesh in one region, cut into theirs
    /// afterwards. The scene can only draw a complete mesh: a job that had
    /// some of its faces staged, and waited for the memory of the others, kept
    /// from the other jobs what they waited for in turn. Above a size
    /// ([`StagingPool::largest_batch`]) the faces are staged one by one.
    ///
    /// None selects individual writes. After a single allocation timeout
    /// return empty slots so the caller can use the bytes it already has.
    pub fn together(pool: &StagingPool, faces: &[Option<aurora_mesh::build::Geometry>]) -> Option<Vec<Option<Self>>> {
        if faces.len() < 2 {
            return None;
        }
        let limit = pool.largest_batch();
        let mut size = 0;
        let mut parts = Vec::with_capacity(faces.len());
        for face in faces.iter().flatten() {
            let streams = MeshStreams::new(&face.vertices, face.skin.as_deref(), &face.indices)?;
            let len = align(streams.size());
            size += len;
            if size > limit {
                return None;
            }
            parts.push((len, streams));
        }
        if parts.len() < 2 {
            return None;
        }
        let batch = pool.stage_as(Use::Mesh, size, |dst| {
            let mut start = 0;
            for (len, streams) in &parts {
                let end = start + *len as usize;
                streams.write(&mut dst.slice(start..end));
                start = end;
            }
        });
        let sizes: Vec<u64> = parts.iter().map(|(len, _)| *len).collect();
        let mut regions = batch.map(|batch| batch.split(&sizes).into_iter());
        let mut parts = parts.into_iter();
        let slot = |face: &Option<_>| {
            face.as_ref()?;
            let (_, streams) = parts.next()?;
            Some(streams.staged(regions.as_mut()?.next()?))
        };
        Some(faces.iter().map(slot).collect())
    }

    /// Byte ranges (offset, size) of the vertices, the skin stream and the
    /// padded indices inside the staged region.
    pub(crate) fn ranges(&self) -> [(u64, u64); 3] {
        mesh_ranges(self.vertex_count, self.index_count, self.skinned)
    }
}

fn mesh_ranges(vertex_count: u32, index_count: u32, skinned: bool) -> [(u64, u64); 3] {
    let v = vertex_count as u64 * std::mem::size_of::<Vertex>() as u64;
    let sk = if skinned {
        vertex_count as u64 * std::mem::size_of::<SkinVertex>() as u64
    } else {
        0
    };
    let i = ((index_count as u64 + 1) & !1) * 2;
    [(0, v), (v, sk), (v + sk, i)]
}

/// Per-frame copies of the staged data, recorded by the main thread and
/// submitted just before the frame.
pub struct UploadQueue {
    pool: Arc<StagingPool>,
    /// The regions let go of, where the pool lies in the memory of the PC.
    dropped: Option<Receiver<Region>>,
    encoder: Option<wgpu::CommandEncoder>,
    /// Bytes of the copies recorded since [`Self::take_copied`]
    /// (AURORA_PROFILE).
    copied: u64,
}

impl UploadQueue {
    /// The staging memory of a device: in the memory of the PC, or else in
    /// chunks of `size`.
    pub fn for_device(device: &wgpu::Device, size: PoolSize) -> Self {
        let asked = std::env::var("AURORA_STAGING_MB").ok();
        host_memory::available(device)
            .and_then(|available| host_bytes(available, asked.as_deref()))
            .and_then(|bytes| Self::in_host(device, bytes, size))
            .unwrap_or_else(|| Self::sized(device, size))
    }

    /// `bytes` in the memory of the PC, for a card that chunks of `size` would
    /// serve. None where it cannot be had.
    pub fn in_host(device: &wgpu::Device, bytes: u64, size: PoolSize) -> Option<Self> {
        let (pool, dropped) = HostPool::new(device, bytes)?;
        Some(Self::over(Memory::Host(pool), Some(dropped), size))
    }

    /// Chunks that wgpu maps; `small`: as for a GPU with little memory.
    pub fn new(device: &wgpu::Device, small: bool) -> Self {
        Self::sized(device, if small { PoolSize::Small } else { PoolSize::Large })
    }

    pub fn sized(device: &wgpu::Device, size: PoolSize) -> Self {
        Self::over(Memory::Chunks(ChunkPool::new(device, size)), None, size)
    }

    fn over(memory: Memory, dropped: Option<Receiver<Region>>, size: PoolSize) -> Self {
        UploadQueue {
            pool: StagingPool::with(memory, size),
            dropped,
            encoder: None,
            copied: 0,
        }
    }

    /// Only at startup, before a job can hold the pool. Leave both sides
    /// disabled if it is already shared.
    pub(crate) fn configure_skin_slots(&mut self, policy: Option<crate::SkinSlotWeights>) -> Option<crate::SkinSlotWeights> {
        Arc::get_mut(&mut self.pool)?.skin_slots = policy.clone();
        policy
    }

    pub fn pool(&self) -> &Arc<StagingPool> {
        &self.pool
    }

    /// Before recording copies this frame.
    pub fn prepare(&self) {
        self.prepare_for(false, false);
    }

    /// As [`prepare`](Self::prepare). `again`: later in the same frame, for
    /// what the jobs staged meanwhile. `starved`: textures, or meshes, wait
    /// in the open chunk and none of them can be copied.
    pub fn prepare_for(&self, again: bool, starved: bool) {
        if let Memory::Chunks(pool) = &self.pool.memory {
            pool.prepare(again, starved);
        }
    }

    /// The upload encoder of this frame.
    pub fn encoder(&mut self, device: &wgpu::Device) -> &mut wgpu::CommandEncoder {
        self.encoder.get_or_insert_with(|| {
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("streaming uploads"),
            })
        })
    }

    /// Copy `size` bytes at `at` of a staged region into a buffer (offsets
    /// and size multiples of 4).
    pub fn copy_to_buffer(&mut self, device: &wgpu::Device, staged: &Staged, (at, size): (u64, u64), dst: &wgpu::Buffer, dst_offset: u64) {
        if size == 0 {
            return;
        }
        let src = staged.buffer().clone();
        let offset = staged.offset() + at;
        self.encoder(device).copy_buffer_to_buffer(&src, offset, dst, dst_offset, size);
        self.copied += size;
    }

    /// Copy staged levels into `layer` of a texture array, level `i` of the
    /// chain into mip `i`.
    pub fn copy_to_layer(&mut self, device: &wgpu::Device, staged: &StagedTexture, texture: &wgpu::Texture, layer: u32, count: u32) {
        let src = staged.data.buffer().clone();
        let base = staged.data.offset();
        self.copied += staged
            .levels
            .iter()
            .take(count as usize)
            .map(|l| l.bytes_per_row as u64 * staged.format.rows(l.height) as u64)
            .sum::<u64>();
        let enc = self.encoder(device);
        for (i, l) in staged.levels.iter().take(count as usize).enumerate() {
            let (width, height) = staged.format.copy_extent(l.width, l.height);
            enc.copy_buffer_to_texture(
                wgpu::TexelCopyBufferInfo {
                    buffer: &src,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: base + l.offset,
                        bytes_per_row: Some(l.bytes_per_row),
                        rows_per_image: Some(staged.format.rows(l.height)),
                    },
                },
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: i as u32,
                    origin: wgpu::Origin3d { x: 0, y: 0, z: layer },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
        }
    }

    /// Submit the recorded copies at this point of the frame, followed by
    /// `then` (an arena growth or another copy that must see them): recorded
    /// in the frame's journal, after the writes made so far.
    pub fn flush(&mut self, writes: &mut GpuWrites, then: Option<wgpu::CommandEncoder>) {
        writes.submit(self.encoder.take().into_iter().chain(then).collect());
    }

    /// Bytes of the staged copies recorded since the last call: the
    /// frame's streamed uploads (AURORA_PROFILE).
    pub fn take_copied(&mut self) -> u64 {
        std::mem::take(&mut self.copied)
    }

    /// End of the frame on the main thread: the copies recorded since the
    /// last flush, to submit before the passes that read them, and the
    /// memory that comes back once they are submitted.
    pub fn take_frame(&mut self) -> FrameUploads {
        let back = match (&self.pool.memory, &self.dropped) {
            (Memory::Host(pool), Some(dropped)) => Back::Host(pool.leaving(dropped)),
            (Memory::Chunks(pool), _) => Back::Chunks(pool.leaving()),
            (Memory::Host(_), None) => unreachable!("made with it"),
        };
        FrameUploads {
            encoder: self.encoder.take(),
            back,
            blocks: None,
            go_over: None,
        }
    }
}

/// The streamed copies of one frame, handed to whoever submits the frame.
pub struct FrameUploads {
    encoder: Option<wgpu::CommandEncoder>,
    back: Back,
    /// The geometry's memory that this frame is the last one to know of
    /// (`GeometryArena::end_frame`).
    pub(crate) blocks: Option<crate::geometry_memory::Leaving>,
    /// It draws the geometry from other buffers than the frame before, and
    /// submits this after [`Self::take_commands`].
    pub(crate) go_over: Option<crate::geometry_memory::GoOver>,
}

/// What nothing copies from any more once a frame is submitted.
enum Back {
    Host(Leaving),
    Chunks(Emptied),
}

impl FrameUploads {
    /// Another view shares the submitted scene and uploads no assets a second time.
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    pub(crate) fn empty_sibling(&self) -> Self {
        Self {
            encoder: None,
            back: match &self.back {
                Back::Host(leaving) => Back::Host(leaving.none()),
                Back::Chunks(emptied) => Back::Chunks(emptied.none()),
            },
            blocks: None,
            go_over: None,
        }
    }
    /// The recorded copies, to submit before the frame.
    pub fn take_commands(&mut self) -> Option<wgpu::CommandBuffer> {
        self.encoder.take().map(|e| e.finish())
    }

    /// After the submit that consumed [`Self::take_commands`] (and the
    /// journal's own submits before it), on the same `queue`: what they
    /// copied from comes back to the pool, and what no mesh lies in any more
    /// to the driver.
    pub fn after_submit(self, queue: &wgpu::Queue) {
        debug_assert!(self.encoder.is_none(), "staged copies dropped without a submit");
        debug_assert!(self.go_over.is_none(), "the geometry's other buffers used without their content");
        if let Some(blocks) = self.blocks {
            blocks.submitted(queue);
        }
        match self.back {
            Back::Host(leaving) => leaving.submitted(queue),
            Back::Chunks(emptied) => emptied.submitted(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn the_staging_memory_follows_that_of_the_pc() {
        const GB: u64 = 1 << 30;
        assert_eq!(host_bytes(2 * GB, None), Some(64 << 20), "a small PC");
        assert_eq!(host_bytes(8 * GB, None), Some(128 << 20));
        assert_eq!(host_bytes(8 * GB + 77, None), Some(128 << 20), "whole megabytes");
        assert_eq!(host_bytes(64 * GB, None), Some(256 << 20));
        // as asked for a measure
        assert_eq!(host_bytes(64 * GB, Some("64")), Some(64 << 20));
        assert_eq!(host_bytes(64 * GB, Some("0")), None, "the chunks");
        assert_eq!(host_bytes(64 * GB, Some("much")), Some(256 << 20));
        // the largest chain is one region of the smallest
        let (_, full) = level_layout(TexelFormat::Rgba8, (0..=11).map(|d| (2048 >> d, 2048 >> d)));
        assert!(full <= HOST_BYTES.start() / 2);
    }

    /// Who can choose makes the same picture over either kind of memory.
    #[test]
    fn a_card_with_little_memory_is_asked_for_smaller_pictures() {
        let (_, full) = level_layout(TexelFormat::Rgba8, (0..=11).map(|d| (2048 >> d, 2048 >> d)));
        on_both(|_, _, uploads| {
            let pool = uploads.pool();
            assert_eq!(pool.max_region_bytes(), PoolSize::Small.largest_chunk());
            assert!(pool.max_region_bytes() < full && pool.max_region_bytes() <= pool.largest_region_bytes());
        });
    }

    /// A device, and a queue over each kind of memory in turn, of 64 MB: those
    /// of a card with little memory.
    fn on_both(run: impl Fn(&wgpu::Device, &wgpu::Queue, UploadQueue)) {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        match UploadQueue::in_host(&device, 64 << 20, PoolSize::Small) {
            Some(uploads) => run(&device, &queue, uploads),
            None => eprintln!("no memory of the PC on this backend: skipped"),
        }
        run(&device, &queue, UploadQueue::new(&device, true));
    }

    /// The end of a frame: what it recorded is submitted, and what it copied
    /// from comes back.
    fn frame(uploads: &mut UploadQueue, queue: &wgpu::Queue) {
        let mut frame = uploads.take_frame();
        queue.submit(frame.take_commands());
        frame.after_submit(queue);
    }

    /// Enough frames for the open chunk to close, whatever waits in the others.
    fn close(uploads: &UploadQueue) {
        for _ in 0..10 {
            uploads.prepare();
        }
    }

    /// Copies of the regions one after the other, read back: `sizes` bytes of
    /// each.
    fn read_back(device: &wgpu::Device, queue: &wgpu::Queue, uploads: &mut UploadQueue, staged: Vec<Staged>, sizes: &[usize]) -> Vec<u8> {
        let total: usize = sizes.iter().sum();
        let dst = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: crate::readback::readback_size(total as u64),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        close(uploads);
        let mut at = 0;
        for (n, (region, &size)) in staged.iter().zip(sizes).enumerate() {
            assert!(region.ready(), "region {n}");
            uploads.copy_to_buffer(device, region, (0, size as u64), &dst, at as u64);
            at += size;
        }
        drop(staged);
        frame(uploads, queue);
        dst.map_async(wgpu::MapMode::Read, .., |r| r.expect("map"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        dst.get_mapped_range(..).expect("mapped")[..total].to_vec()
    }

    /// The main thread's staging never waits: with all the memory in use it
    /// gives up at once where `stage` would wait 100 ms (GPU test).
    #[test]
    #[ignore]
    fn try_stage_gives_up_at_once() {
        on_both(|_, _, uploads| {
            let pool = uploads.pool().clone();
            assert!(pool.try_stage(64, |_| {}).is_some(), "room");
            let rgba = [(1, 1, &[10, 20, 30, 128][..])];
            assert!(StagedTexture::try_new(&pool, &rgba).is_some());
            let part = 16 << 20;
            let held: Vec<Staged> = std::iter::from_fn(|| pool.try_stage(part, |_| {})).take(64).collect();
            assert!(!held.is_empty() && held.len() < 5);
            // (and the small holes that are left)
            let small: Vec<Staged> = std::iter::from_fn(|| pool.try_stage(256 << 10, |_| {})).take(256).collect();
            let start = Instant::now();
            assert!(pool.try_stage(part, |_| {}).is_none());
            assert!(StagedTexture::try_new(&pool, &[(512, 128, &vec![0; 512 * 128 * 4][..])]).is_none());
            assert!(start.elapsed() < STAGE_WAIT / 2, "it did not wait");
            assert!(pool.room() < 256 << 10);
            assert!(
                pool.try_stage(pool.largest_region_bytes() + 4, |_| {}).is_none(),
                "larger than a region"
            );
            drop((held, small));
        });
    }

    /// The jobs wait for memory that may come back, and no longer once nothing
    /// has moved in the pool for a while, however many they are (GPU test).
    #[test]
    #[ignore]
    fn nobody_waits_for_a_pool_that_gives_nothing_back() {
        on_both(|device, queue, mut uploads| {
            let pool = uploads.pool().clone();
            let part = 16 << 20;
            let stage = || pool.stage(part, |_| {});
            // (an old pool with room is as good as another)
            pool.age(2 * STAGE_STILL);
            let held: Vec<Staged> = std::iter::from_fn(|| pool.try_stage(part, |_| {})).collect();
            assert!(held.len() >= 3);
            let start = Instant::now();
            assert!(stage().is_none() && start.elapsed() >= STAGE_WAIT, "it may come back");
            // the device is lost: each of a long queue would wait as long
            pool.age(2 * STAGE_STILL);
            let start = Instant::now();
            assert!((0..50).all(|_| stage().is_none()));
            assert!(start.elapsed() < STAGE_WAIT, "{:?}", start.elapsed());
            // frames again: what comes back is waited for, and taken
            drop(held);
            close(&uploads);
            frame(&mut uploads, queue);
            device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            assert!(stage().is_some());
            pool.age(STAGE_STILL / 2);
            let start = Instant::now();
            let held: Vec<Staged> = std::iter::from_fn(|| pool.try_stage(part, |_| {})).collect();
            assert!(stage().is_none() && start.elapsed() >= STAGE_WAIT, "it moved a moment ago");
            drop(held);
        });
    }

    /// A job that panics as it writes (a record that unpacks wrong) loses its
    /// own region only: those of the others go on, and its place comes back
    /// (GPU test).
    #[test]
    #[ignore]
    fn a_panic_while_writing_gives_the_place_back() {
        on_both(|device, queue, mut uploads| {
            let pool = uploads.pool().clone();
            let all = pool.room();
            let other = pool.stage(64, |to| to.copy_from_slice(&[7; 256])).expect("room");
            for size in [64, 1 << 20] {
                let write = std::panic::AssertUnwindSafe(|| pool.stage(size, |_| panic!("on purpose")));
                assert!(std::panic::catch_unwind(write).is_err());
                assert!(pool.try_stage(size, |_| {}).is_some(), "nothing is held");
            }
            assert_eq!(read_back(device, queue, &mut uploads, vec![other], &[256]), [7; 256]);
            assert_eq!(pool.room(), all);
        });
    }

    /// After a device loss the viewer makes a new pool: what a job staged in
    /// the old one is told apart (GPU test).
    #[test]
    #[ignore]
    fn data_staged_in_another_pool_is_told_apart() {
        on_both(|device, _, old| {
            let new = UploadQueue::new(device, true);
            let staged = old.pool().stage(64, |_| {}).expect("staged");
            assert!(staged.is_from(old.pool()));
            assert!(!staged.is_from(new.pool()));
        });
    }

    /// Regions of all sizes, written by many jobs side by side, and each
    /// reaches the GPU as it was written (GPU test).
    #[test]
    #[ignore]
    fn what_many_jobs_write_at_once_arrives_whole() {
        on_both(|device, queue, mut uploads| {
            let pool = uploads.pool().clone();
            const JOBS: usize = 12;
            const EACH: usize = 100;
            let size = |n: usize| 4 * (1 + n * 7919 % if n.is_multiple_of(97) { 200_000 } else { 9_000 });
            let pattern = |n: usize| -> Vec<u8> { (0..size(n)).map(|b| (b * 13 + n * 37) as u8).collect() };
            for _ in 0..3 {
                let job = |job: usize| {
                    let one = |i: usize| {
                        let data = pattern(job * EACH + i);
                        // (a region ends where the next one may begin)
                        pool.stage(data.len() as u64, |dst| dst.slice(..data.len()).copy_from_slice(&data))
                            .expect("room in the pool")
                    };
                    (0..EACH).map(one).collect::<Vec<_>>()
                };
                let staged: Vec<Staged> = std::thread::scope(|s| {
                    let jobs: Vec<_> = (0..JOBS).map(|n| s.spawn(move || job(n))).collect();
                    jobs.into_iter().flat_map(|j| j.join().expect("job")).collect()
                });
                let sizes: Vec<usize> = (0..staged.len()).map(size).collect();
                let got = read_back(device, queue, &mut uploads, staged, &sizes);
                let mut at = 0;
                for (n, size) in sizes.into_iter().enumerate() {
                    assert!(got[at..at + size] == pattern(n)[..], "region {n}");
                    at += size;
                }
            }
        });
    }

    /// Regions staged from several threads at once, copied into a buffer and
    /// read back, over enough rounds that all the memory is written again
    /// several times. Needs a GPU, so not run by check.ps1:
    /// `cargo test --workspace staging_round_trip -- --ignored`.
    #[test]
    #[ignore]
    fn staging_round_trip_on_the_gpu() {
        on_both(|device, queue, mut uploads| {
            let pool = uploads.pool().clone();
            assert_eq!(pool.bytes(), 64 << 20);
            // larger than a region: the caller keeps its data
            assert!(pool.stage(pool.largest_region_bytes() + 4, |_| {}).is_none());
            const REGION: usize = 3 << 20;
            const PER_ROUND: usize = 8;
            let pattern = |round: usize, i: usize| -> Vec<u8> { (0..REGION).map(|b| (b * 7 + i * 31 + round * 101) as u8).collect() };
            // 12 rounds of 24 MB through a 64 MB pool: it must come back
            for round in 0..12 {
                let staged: Vec<Staged> = std::thread::scope(|s| {
                    let write = |i: usize| {
                        let data = pattern(round, i);
                        pool.stage(REGION as u64, |dst| dst.copy_from_slice(&data))
                            .expect("room in the pool")
                    };
                    let jobs: Vec<_> = (0..PER_ROUND).map(|i| s.spawn(move || write(i))).collect();
                    jobs.into_iter().map(|j| j.join().expect("job")).collect()
                });
                let got = read_back(device, queue, &mut uploads, staged, &[REGION; PER_ROUND]);
                for i in 0..PER_ROUND {
                    assert!(
                        got[i * REGION..(i + 1) * REGION] == pattern(round, i)[..],
                        "round {round} region {i}"
                    );
                }
            }
        });
    }

    #[test]
    fn mesh_streams_count_index_padding_and_omit_a_short_skin() {
        let v = [Vertex::default(); 3];
        let sk = [SkinVertex::default(); 3];
        let i = [2, 0, 1];
        let short = MeshStreams::new(&v, Some(&sk[..2]), &i).unwrap();
        assert_eq!(short.size(), 80);
        assert!(short.skin.is_empty());
        assert_eq!(MeshStreams::new(&v, Some(&sk), &i).unwrap().size(), 116);
        assert_eq!(MeshStreams::new(&v, None, &[2, 0, 1, 1]).unwrap().size(), 80);
        assert!(MeshStreams::new(&[], None, &i).is_none());
        assert!(MeshStreams::new(&v, None, &[]).is_none());
    }

    /// The two material slots have different stream layouts. They are written
    /// in one region, and each lets go of its own part (GPU test).
    #[test]
    #[ignore]
    fn the_faces_of_a_mesh_share_a_region_and_leave_one_by_one() {
        use aurora_mesh::build::Geometry;
        let v = Vertex::new([1.0, 2.0, 3.0], [0.0, 1.0, 0.0], [0.75, 0.5]);
        let sk = SkinVertex {
            joints: [3, 2, 1, 0],
            weights: [32768, 32767, 0, 0],
        };
        let first = Geometry {
            vertices: vec![v; 3],
            indices: vec![2, 0, 1],
            skin: None,
        };
        let second = Geometry {
            vertices: vec![v; 4],
            indices: vec![0, 1, 3, 2, 1, 0],
            skin: Some(vec![sk; 4]),
        };
        let mut expected = Vec::<u8>::new();
        expected.extend_from_slice(bytemuck::cast_slice(&first.vertices));
        expected.extend_from_slice(bytemuck::cast_slice(&[2u16, 0, 1, 1]));
        expected.extend_from_slice(bytemuck::cast_slice(&second.vertices));
        expected.extend_from_slice(bytemuck::cast_slice(second.skin.as_ref().unwrap()));
        expected.extend_from_slice(bytemuck::cast_slice(&second.indices));
        let faces = [None, Some(first), None, Some(second)];
        on_both(|device, queue, mut uploads| {
            let pool = uploads.pool().clone();
            let all = pool.room();
            assert!(StagedMesh::together(&pool, &faces[..2]).is_none(), "one face alone");
            // (only one of them would fit at the end of this chunk)
            let previous = pool.stage(pool.largest_region_bytes() - STAGING_ALIGN, |_| {}).expect("room");
            let mut batch = StagedMesh::together(&pool, &faces).expect("group");
            assert!(batch[0].is_none() && batch[2].is_none());
            let (a, b) = (batch[1].take().expect("first"), batch[3].take().expect("second"));
            assert_eq!(a.data.buffer(), b.data.buffer());
            assert_eq!(b.data.offset(), a.data.offset() + STAGING_ALIGN);
            assert_eq!((a.skinned, a.index_count, b.skinned, b.index_count), (false, 3, true, 6));
            close(&uploads);
            let dst = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: crate::readback::readback_size(expected.len() as u64),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut offset = 0;
            for face in [a, b] {
                assert!(face.data.ready() && face.data.is_from(&pool));
                for range in face.ranges() {
                    if range.1 > 0 {
                        uploads.copy_to_buffer(device, &face.data, range, &dst, offset);
                        offset += range.1;
                    }
                }
            }
            assert_eq!(offset, expected.len() as u64);
            drop(previous);
            frame(&mut uploads, queue);
            dst.map_async(wgpu::MapMode::Read, .., |r| r.expect("map"));
            device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            assert_eq!(&dst.get_mapped_range(..).expect("mapped")[..expected.len()], &expected);
            dst.unmap();
            assert_eq!(pool.room(), all, "all of it came back");
        });
    }

    #[test]
    fn mesh_ranges_follow_each_other() {
        // 3 vertices of 24 bytes, a skin stream of 12, 5 indices padded to 6
        assert_eq!(mesh_ranges(3, 5, true), [(0, 72), (72, 36), (108, 12)]);
        assert_eq!(mesh_ranges(3, 6, false), [(0, 72), (72, 0), (72, 12)]);
        // every offset and size suits a buffer copy
        for r in mesh_ranges(7, 9, true) {
            assert!(r.0 % wgpu::COPY_BUFFER_ALIGNMENT == 0 && r.1 % wgpu::COPY_BUFFER_ALIGNMENT == 0);
        }
    }

    #[test]
    fn levels_are_aligned() {
        let (levels, size) = level_layout(TexelFormat::Rgba8, [(64, 32), (32, 16), (16, 8), (1, 1)]);
        // 64 px rows are 256 bytes: tight; smaller rows are padded
        assert_eq!(levels[0].bytes_per_row, 256);
        assert_eq!(levels[1].offset, 256 * 32);
        assert_eq!(levels[1].bytes_per_row, 256);
        assert_eq!(levels[2].offset, 256 * 32 + 256 * 16);
        assert_eq!(levels[3].bytes_per_row, 256);
        assert_eq!(size, levels[3].offset + 256);
        assert!(levels.iter().all(|l| l.offset % STAGING_ALIGN == 0));
        let (big, size) = level_layout(TexelFormat::Rgba8, [(1024, 512)]);
        assert_eq!((big[0].bytes_per_row, size), (4096, 4096 * 512));
    }

    #[test]
    fn bc7_levels_are_rows_of_blocks() {
        // 40 × 12 texels: 10 × 3 blocks, rows of 160 bytes padded to 256;
        // then 20 × 6 (5 × 2 blocks) and a 1 × 1 level in one block
        let (levels, size) = level_layout(TexelFormat::Bc7, [(40, 12), (20, 6), (1, 1)]);
        assert_eq!(levels.iter().map(|l| l.bytes_per_row).collect::<Vec<_>>(), [256, 256, 256]);
        assert_eq!(levels.iter().map(|l| l.offset).collect::<Vec<_>>(), [0, 768, 1280]);
        assert_eq!(size, 1536);
        assert_eq!(TexelFormat::Bc7.copy_extent(20, 6), (20, 8));
        assert_eq!(TexelFormat::Bc7.copy_extent(1, 1), (4, 4));
        assert_eq!(TexelFormat::Rgba8.copy_extent(1, 1), (1, 1));
        let l0: Vec<u8> = (0..10 * 3 * 16).map(|i| (i / 160) as u8 + 1).collect();
        let l1 = vec![7u8; 5 * 2 * 16];
        let l2 = vec![9u8; 16];
        let mut out = vec![0u8; size as usize];
        write_levels(
            &mut wgpu::WriteOnly::from(out.as_mut_slice()),
            TexelFormat::Bc7,
            &levels,
            &[&l0, &l1, &l2],
        );
        // each row of blocks at the start of its padded row
        assert_eq!((out[0], out[159], out[160], out[256], out[512]), (1, 1, 0, 2, 3));
        assert_eq!((out[768], out[768 + 79], out[768 + 80], out[1024]), (7, 7, 0, 7));
        assert_eq!((out[1280], out[1280 + 15], out[1280 + 16]), (9, 9, 0));
    }

    #[test]
    fn levels_are_written_row_by_row() {
        let l0: Vec<u8> = (0..64 * 2 * 4).map(|i| i as u8).collect();
        let l1: Vec<u8> = (0..4u8).map(|i| 200 + i).collect();
        let (levels, size) = level_layout(TexelFormat::Rgba8, [(64, 2), (1, 1)]);
        let mut out = vec![0u8; size as usize];
        write_levels(
            &mut wgpu::WriteOnly::from(out.as_mut_slice()),
            TexelFormat::Rgba8,
            &levels,
            &[&l0, &l1],
        );
        assert_eq!(&out[..512], &l0[..]);
        assert_eq!(&out[512..516], &l1[..]);
        assert!(out[516..].iter().all(|&b| b == 0));
        // a padded level: 2 px rows of 8 bytes in 256-byte rows
        let px: Vec<u8> = (1..=16).collect();
        let (levels, size) = level_layout(TexelFormat::Rgba8, [(2, 2)]);
        let mut out = vec![0u8; size as usize];
        write_levels(&mut wgpu::WriteOnly::from(out.as_mut_slice()), TexelFormat::Rgba8, &levels, &[&px]);
        assert_eq!(&out[..8], &px[..8]);
        assert_eq!(&out[256..264], &px[8..]);
        assert!(out[8..256].iter().all(|&b| b == 0));
    }
}
