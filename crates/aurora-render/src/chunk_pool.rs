//! Staging memory in chunks that wgpu maps: where the backend is not Vulkan,
//! or when its driver refuses the memory of host_memory.rs.
//!
//! wgpu lets no copy read a buffer that the CPU has mapped, so a chunk comes
//! back as a whole: once closed, unmapped (no job still writing), its copies
//! submitted and nothing staged in it still pending, it is mapped again
//! (`map_async`) and is empty.
//!
//! Chunk life: open (jobs allocate and write) → closed at the next
//! [`ChunkPool::prepare`] → unmapped when no job writes in it any more
//! (its staged data can be copied from then on) → taken out with the frame
//! that follows the drop of its last region ([`InChunk`]), mapping again
//! after that frame's submit → free.

use crate::frame_priority::AtNormal;
use crate::upload::{STAGE_STILL, STAGE_WAIT};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

/// Chunks of the pool and their size: 8 × 32 MB (a 2048² texture with its
/// mips is 22 MB), or 4 × 16 MB on a GPU with little memory.
const CHUNKS: [u64; 8] = [32 << 20; 8];
const CHUNKS_SMALL: [u64; 4] = [16 << 20; 4];
/// Where the CPU can map little video memory (`vram::SMALL_MAPPABLE_MB`):
/// two full 2048² RGBA chains still fit, one per large chunk. Two small
/// chunks let the next decodes stage their levels while both large chunks
/// wait for submission and remapping. The total stays at 64 MiB.
const CHUNKS_WINDOW: [u64; 4] = [2 << 20, 2 << 20, 28 << 20, 32 << 20];

/// The chunks that a GPU gets where its driver gives no other memory and, whatever
/// the memory, how large the pictures made for it may be
/// (`StagingPool::max_region_bytes`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolSize {
    /// 8 × 32 MB.
    Large,
    /// 4 × 16 MB: a GPU with little memory (integrated, or under 4 GB).
    Small,
    /// 64 MiB in four chunks: a GPU with memory to spare whose mappable video memory
    /// the large pool would fill alone (no Resizable BAR, #2171).
    Window,
}

impl PoolSize {
    /// Those of a GPU: `vram_mb` its video memory, `mappable_mb` the
    /// part of it the CPU can map (`vram::mappable_mb`), None when unknown.
    pub fn choose(integrated: bool, vram_mb: Option<u64>, mappable_mb: Option<u64>) -> Self {
        Self::choose_for(integrated, false, vram_mb, mappable_mb)
    }

    /// A unified Mac can stage a full 2048² mip chain even on the 64 MiB
    /// budget (Window). Reserve 256 MiB only with an 8 GiB working set.
    pub fn choose_for(integrated: bool, unified: bool, vram_mb: Option<u64>, mappable_mb: Option<u64>) -> Self {
        if unified {
            let budget = vram_mb.unwrap_or(0).min(mappable_mb.unwrap_or(u64::MAX));
            return if vram_mb.unwrap_or(0) < crate::vram::SMALL_CARD_MB {
                Self::Small
            } else if budget < 8192 {
                Self::Window
            } else {
                Self::Large
            };
        }
        if integrated || vram_mb.is_some_and(|mb| mb < crate::vram::SMALL_CARD_MB) {
            PoolSize::Small
        } else if mappable_mb.is_some_and(|mb| mb < crate::vram::SMALL_MAPPABLE_MB) {
            PoolSize::Window
        } else {
            PoolSize::Large
        }
    }

    /// Mapped buffer sizes in ascending order, largest taken first.
    fn chunks(self) -> &'static [u64] {
        match self {
            PoolSize::Large => &CHUNKS,
            PoolSize::Small => &CHUNKS_SMALL,
            PoolSize::Window => &CHUNKS_WINDOW,
        }
    }

    /// The most that one of its chunks holds.
    pub fn largest_chunk(self) -> u64 {
        self.chunks().last().copied().unwrap_or(0)
    }

    /// What a producer that chooses its size asks at most, of a memory whose
    /// largest region has `largest` bytes.
    pub fn most_asked(self, largest: u64) -> u64 {
        largest.min(self.largest_chunk())
    }
}

/// Up to this size (a texture of 128 texels a side, a small mesh) a job writes
/// without waiting for its turn: all the jobs' together are little, and none
/// of them can be stopped by the system while the others wait for it.
const WITHOUT_TURN: u64 = 64 << 10;
/// A chunk with data stays open at most this many frames.
const OPEN_FRAMES: u32 = 8;

struct Chunk {
    buffer: wgpu::Buffer,
    /// Jobs writing in this chunk right now (counted at allocation, under
    /// the pool lock, released when their view is dropped).
    writers: AtomicU32,
    /// Regions of this chunk not dropped yet.
    staged: AtomicU32,
    /// Closed and unmapped: its regions can be copied.
    unmapped: AtomicBool,
}

impl Chunk {
    fn size(&self) -> u64 {
        self.buffer.size()
    }
}

/// An open chunk and its next free offset.
struct Open {
    chunk: Arc<Chunk>,
    offset: u64,
    /// Frames (`prepare` calls) since it was opened.
    frames: u32,
}

struct PoolState {
    open: Option<Open>,
    /// Mapped and empty, largest last.
    free: Vec<Arc<Chunk>>,
    /// Closed: waiting to be unmapped, then recycled.
    closed: Vec<Arc<Chunk>>,
    /// When a chunk was last opened, or came back.
    moved: Instant,
}

/// Chunks whose mapping completed (and whether it succeeded), and the
/// signal for the jobs waiting for one.
type Returned = Arc<(Mutex<Vec<(Arc<Chunk>, bool)>>, Condvar)>;

/// The chunks, shared by the background jobs and the renderer.
pub(crate) struct ChunkPool {
    state: Mutex<PoolState>,
    /// Memory of the pool (bytes) and size of its largest chunk.
    total: u64,
    chunk_bytes: u64,
    /// Chunks mapped again (pushed by the `map_async` callbacks, which
    /// take no other lock).
    returned: Returned,
    /// Held by the job writing into staging memory (see `stage`).
    write_turn: Mutex<()>,
}

/// The right to write a large region.
struct WriteTurn<'a> {
    // (given back before the priority)
    _held: std::sync::MutexGuard<'a, ()>,
    _priority: Option<AtNormal>,
}

/// A region written in a chunk, which is not recycled while one of its
/// regions is alive.
pub(crate) struct InChunk {
    chunk: Arc<Chunk>,
    offset: u64,
}

impl InChunk {
    /// The data can be copied: its chunk is closed and unmapped.
    pub fn ready(&self) -> bool {
        self.chunk.unmapped.load(Ordering::Acquire)
    }

    pub fn buffer(&self) -> &wgpu::Buffer {
        &self.chunk.buffer
    }

    /// Where it begins in the buffer.
    pub fn offset(&self) -> u64 {
        self.offset
    }

    /// Parts of it that follow each other, of `sizes` bytes, held one by one.
    pub fn split(self, sizes: &[u64]) -> Vec<InChunk> {
        let mut offset = self.offset;
        let part = |&size: &u64| {
            self.chunk.staged.fetch_add(1, Ordering::Relaxed);
            let part = InChunk {
                chunk: self.chunk.clone(),
                offset,
            };
            offset += size;
            part
        };
        // (this one is dropped after they are all made: its chunk cannot
        // leave in between)
        sizes.iter().map(part).collect()
    }
}

impl Drop for InChunk {
    fn drop(&mut self) {
        self.chunk.staged.fetch_sub(1, Ordering::AcqRel);
    }
}

/// A job that writes in a chunk.
struct Writing<'a>(&'a Chunk);

impl Drop for Writing<'_> {
    fn drop(&mut self) {
        self.0.writers.fetch_sub(1, Ordering::AcqRel);
    }
}

impl ChunkPool {
    pub fn new(device: &wgpu::Device, size: PoolSize) -> Self {
        let chunks = size.chunks();
        let free = chunks
            .iter()
            .map(|&chunk_bytes| {
                Arc::new(Chunk {
                    buffer: device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("streaming staging"),
                        size: chunk_bytes,
                        usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
                        mapped_at_creation: true,
                    }),
                    writers: AtomicU32::new(0),
                    staged: AtomicU32::new(0),
                    unmapped: AtomicBool::new(false),
                })
            })
            .collect();
        ChunkPool {
            state: Mutex::new(PoolState {
                open: None,
                free,
                closed: Vec::new(),
                moved: Instant::now(),
            }),
            total: chunks.iter().sum(),
            chunk_bytes: *chunks.last().expect("nonempty staging pool"),
            returned: Default::default(),
            write_turn: Mutex::new(()),
        }
    }

    pub fn bytes(&self) -> u64 {
        self.total
    }

    /// The largest region.
    pub fn largest(&self) -> u64 {
        self.chunk_bytes
    }

    /// The largest mesh written in one region: what fits in even the
    /// smallest chunk.
    pub fn largest_batch(&self) -> u64 {
        CHUNKS_WINDOW[0]
    }

    /// Bytes that can be staged now without waiting for a chunk to come back
    /// (in several regions: a chunk holds its own only).
    pub fn room(&self) -> u64 {
        let mut s = self.lock();
        self.receive(&mut s);
        let open = s.open.as_ref().map_or(0, |o| o.chunk.size() - o.offset.min(o.chunk.size()));
        open + s.free.iter().map(|c| c.size()).sum::<u64>()
    }

    #[cfg(test)]
    pub fn age(&self, by: std::time::Duration) {
        self.lock().moved -= by;
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, PoolState> {
        // a panic in a job while holding the lock leaves plain data behind
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The main thread never waits for the pool: a job (which runs at a
    /// lower priority) may hold the lock; what `prepare` or
    /// `take_recyclable` would have done is done at the next frame.
    fn try_lock(&self) -> Option<std::sync::MutexGuard<'_, PoolState>> {
        match self.state.try_lock() {
            Ok(s) => Some(s),
            Err(std::sync::TryLockError::Poisoned(e)) => Some(e.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => None,
        }
    }

    /// Take back the chunks whose mapping completed.
    fn receive(&self, s: &mut PoolState) {
        let returned = std::mem::take(&mut *self.returned.0.lock().unwrap_or_else(|e| e.into_inner()));
        for (chunk, ok) in returned {
            if ok {
                s.moved = Instant::now();
                chunk.unmapped.store(false, Ordering::Release);
                // Fill the large chunks first. In the window pool the two
                // small ones cover bursts while both large ones are busy.
                if s.free.last().is_some_and(|last| last.size() > chunk.size()) {
                    let at = s.free.partition_point(|c| c.size() <= chunk.size());
                    s.free.insert(at, chunk);
                } else {
                    s.free.push(chunk);
                }
            } else {
                // never expected; the pool goes on with one chunk less
                log::warn!("staging: a chunk could not be mapped again");
            }
        }
    }

    /// Reserve `size` bytes (a multiple of the alignment), write them with
    /// `fill` and return the region. Waits up to [`STAGE_WAIT`] for a chunk
    /// when all are in use, and not at all when nothing has moved for a while
    /// ([`STAGE_STILL`]); None after that or when `size` exceeds a chunk.
    pub fn stage(&self, size: u64, fill: impl FnOnce(&mut wgpu::WriteOnly<'_, [u8]>)) -> Option<InChunk> {
        let (chunk, offset) = self.allocate(size)?;
        // One job writes at a time: staging memory is write-combined, and
        // 30 jobs streaming into it at once stalled every thread of the
        // process, the main one included (a 16 ms frame per wave of
        // textures in AURORA_DEMO_STREAM). One writer still moves ~9 GB/s,
        // far more than a region streams.
        // At a job's own priority the system could stop that one writer, and
        // every job that has something to write with it (62 ms on a busy PC,
        // when 800 textures of a known place had one small level to write:
        // those no longer take a turn).
        let turn = (size > WITHOUT_TURN).then(|| {
            let priority = AtNormal::new();
            WriteTurn {
                _held: self.write_turn.lock().unwrap_or_else(|e| e.into_inner()),
                _priority: Some(priority),
            }
        });
        Self::write(chunk, offset, size, turn, fill)
    }

    /// [`stage`](Self::stage) without waiting. Returns None at once when
    /// a job holds the pool or the write turn, or when no chunk has room.
    pub fn try_stage(&self, size: u64, fill: impl FnOnce(&mut wgpu::WriteOnly<'_, [u8]>)) -> Option<InChunk> {
        if size > self.chunk_bytes {
            return None;
        }
        // the turn first, so that a region is never reserved and left
        // unwritten (a job fills it for a few ms)
        let turn = if size > WITHOUT_TURN {
            let held = match self.write_turn.try_lock() {
                Ok(t) => t,
                Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
                Err(std::sync::TryLockError::WouldBlock) => return None,
            };
            Some(WriteTurn {
                _held: held,
                _priority: None,
            })
        } else {
            None
        };
        let (chunk, offset) = {
            let mut s = self.try_lock()?;
            self.receive(&mut s);
            Self::take_room(&mut s, size)?
        };
        Self::write(chunk, offset, size, turn, fill)
    }

    /// Fill a reserved region, holding the write turn when it is large.
    fn write(
        chunk: Arc<Chunk>,
        offset: u64,
        size: u64,
        _turn: Option<WriteTurn<'_>>,
        fill: impl FnOnce(&mut wgpu::WriteOnly<'_, [u8]>),
    ) -> Option<InChunk> {
        // (both give their place back however this ends: a chunk that seems to
        // be written for ever would never leave, with all that it holds)
        let region = InChunk { chunk, offset };
        let writing = Writing(&region.chunk);
        match region.chunk.buffer.get_mapped_range_mut(offset..offset + size) {
            Ok(mut view) => fill(&mut view.slice(..)),
            Err(e) => {
                // never expected: the chunk is mapped while open
                log::warn!("staging: mapped range unavailable: {e}");
                return None;
            }
        }
        drop(writing);
        Some(region)
    }

    fn allocate(&self, size: u64) -> Option<(Arc<Chunk>, u64)> {
        if size > self.chunk_bytes {
            return None;
        }
        let deadline = Instant::now() + STAGE_WAIT;
        loop {
            let mut s = self.lock();
            self.receive(&mut s);
            if let Some(region) = Self::take_room(&mut s, size) {
                return Some(region);
            }
            // Keep the pool locked until we hold the return list (same
            // order as receive). Otherwise another worker can collect a
            // returned chunk in between, leaving room but no wakeup.
            let (returned, came_back) = &*self.returned;
            let list = returned.lock().unwrap_or_else(|e| e.into_inner());
            let still = s.moved + STAGE_STILL;
            drop(s);
            if list.is_empty() {
                let left = deadline.min(still).checked_duration_since(Instant::now())?;
                // Even at the deadline, check the pool once more: a
                // different waiter may have drained the list already.
                drop(came_back.wait_timeout(list, left).unwrap_or_else(|e| e.into_inner()));
            }
        }
    }

    /// A region of the open chunk, or of the next free one; None when
    /// neither has room (the open one then stays open for smaller
    /// requests).
    fn take_room(s: &mut PoolState, size: u64) -> Option<(Arc<Chunk>, u64)> {
        if s.open.as_ref().is_some_and(|o| o.offset + size <= o.chunk.size()) {
            return Self::bump(s, size);
        }
        // A small returned chunk cannot satisfy a large request. Leave
        // both it and the current open chunk available for smaller jobs.
        let chunk = s.free.pop_if(|c| c.size() >= size)?;
        if let Some(o) = s.open.replace(Open {
            chunk,
            offset: 0,
            frames: 0,
        }) {
            s.closed.push(o.chunk);
        }
        s.moved = Instant::now();
        Self::bump(s, size)
    }

    /// A region of the open chunk (which has room for it).
    fn bump(s: &mut PoolState, size: u64) -> Option<(Arc<Chunk>, u64)> {
        let o = s.open.as_mut()?;
        let offset = o.offset;
        o.offset += size;
        o.chunk.writers.fetch_add(1, Ordering::AcqRel);
        o.chunk.staged.fetch_add(1, Ordering::AcqRel);
        Some((o.chunk.clone(), offset))
    }

    /// Main thread, before copying: close the open chunk (what the jobs
    /// staged so far becomes copyable once they are done writing) and
    /// unmap the closed chunks nobody writes in any more ([`closes`]).
    /// `again`: later in the same frame. `starved`: textures, or meshes,
    /// wait in the open chunk and none of them can be copied.
    pub fn prepare(&self, again: bool, starved: bool) {
        let Some(mut s) = self.try_lock() else {
            return;
        };
        self.receive(&mut s);
        let busy = s.closed.iter().any(|c| c.staged.load(Ordering::Acquire) > 0);
        let largest_free = s.free.last().map_or(0, |c| c.size());
        if let Some(o) = s.open.as_mut() {
            o.frames += u32::from(!again);
        }
        if let Some(o) = s
            .open
            .take_if(|o| closes((o.offset, o.chunk.size(), o.frames), busy, starved, largest_free))
        {
            s.closed.push(o.chunk);
        }
        for c in &s.closed {
            if !c.unmapped.load(Ordering::Acquire) && c.writers.load(Ordering::Acquire) == 0 {
                c.buffer.unmap();
                c.unmapped.store(true, Ordering::Release);
            }
        }
    }

    /// Main thread, when the frame's copies are handed over: the unmapped
    /// chunks with no region left. Every copy out of them is recorded by
    /// now (a copy needs a live region, and a closed chunk gets no new
    /// one), in this frame's encoders or earlier ones; they are mapped
    /// again once those are submitted ([`Emptied::submitted`]).
    pub fn leaving(&self) -> Emptied {
        let mut out = Vec::new();
        self.take_recyclable(&mut out);
        Emptied {
            chunks: out,
            returned: self.returned.clone(),
        }
    }

    fn take_recyclable(&self, out: &mut Vec<Arc<Chunk>>) {
        let Some(mut s) = self.try_lock() else {
            return;
        };
        let mut i = 0;
        while i < s.closed.len() {
            let c = &s.closed[i];
            if c.unmapped.load(Ordering::Acquire) && c.staged.load(Ordering::Acquire) == 0 {
                out.push(s.closed.swap_remove(i));
            } else {
                i += 1;
            }
        }
    }
}

/// The chunks that a frame takes along, mapped again once its copies are
/// submitted.
pub(crate) struct Emptied {
    chunks: Vec<Arc<Chunk>>,
    returned: Returned,
}

impl Emptied {
    /// For another view of the same frame, which copies nothing again.
    pub fn none(&self) -> Self {
        Emptied {
            chunks: Vec::new(),
            returned: self.returned.clone(),
        }
    }

    /// Once the frame's copies are submitted: each chunk comes back free
    /// through `returned`.
    pub fn submitted(self) {
        for chunk in self.chunks {
            let returned = self.returned.clone();
            let back = chunk.clone();
            chunk.buffer.map_async(wgpu::MapMode::Write, .., move |r| {
                returned.0.lock().unwrap_or_else(|e| e.into_inner()).push((back, r.is_ok()));
                returned.1.notify_all();
            });
        }
    }
}

/// Whether the open chunk, `used` of its `size` bytes and open for `frames`
/// frames, is closed now. While closed chunks still hold data to copy
/// (`busy`) and no other chunk of its kind is free, it is left to fill up to
/// half (a chunk closed every frame with little in it would exhaust the
/// pool), a few frames at most. Unless what waits in it is `starved`: the
/// data left in the closed ones are then of the other kind, the meshes of an
/// arrival for example, which a frame places a few of; the textures staged
/// after them waited eight frames in the open one. Another chunk, however
/// small, must be free to go on in.
fn closes((used, size, frames): (u64, u64, u32), busy: bool, starved: bool, largest_free: u64) -> bool {
    let other = largest_free >= size / 2 || (starved && largest_free > 0);
    used > 0 && (!busy || other || used >= size / 2 || frames > OPEN_FRAMES)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::upload::TexelFormat;

    #[test]
    fn unified_mac_staging_follows_the_working_set() {
        for (budget, size) in [
            (None, PoolSize::Small),
            (Some(2048), PoolSize::Small),
            (Some(4096), PoolSize::Window),
            (Some(8192), PoolSize::Large),
        ] {
            assert_eq!(PoolSize::choose_for(true, true, budget, budget), size);
        }
        assert_eq!(PoolSize::choose_for(true, true, Some(36864), Some(246)), PoolSize::Window);
    }

    #[test]
    fn the_open_chunk_is_closed_for_what_nothing_else_can_replace() {
        const MB: u64 = 1 << 20;
        let open = (10 * MB, 32 * MB, 1);
        // nothing else to copy, or another large one to go on in
        assert!(closes(open, false, false, 0));
        assert!(closes(open, true, false, 28 * MB));
        // else it fills up to half, a few frames at most
        assert!(!closes(open, true, false, 2 * MB));
        assert!(closes((16 * MB, 32 * MB, 1), true, false, 0));
        assert!(closes((10 * MB, 32 * MB, OPEN_FRAMES + 1), true, false, 0));
        // textures that wait in it behind the meshes of a closed one: at
        // once, as long as the jobs have somewhere to write meanwhile
        assert!(closes(open, true, true, 2 * MB));
        assert!(!closes(open, true, true, 0));
        assert!(!closes((0, 32 * MB, 20), false, true, 32 * MB), "nothing in it");
    }

    /// The pool of a GPU: small on little memory, 64 MB with room for
    /// full-size chains where only the mappable window is small (#2171), large
    /// elsewhere and when the window is unknown.
    #[test]
    fn pool_size_follows_the_memory_the_cpu_can_map() {
        // Resizable BAR, or no reading (macOS, no such memory type)
        assert_eq!(PoolSize::choose(false, Some(16_000), Some(16_000)), PoolSize::Large);
        assert_eq!(PoolSize::choose(false, Some(16_000), None), PoolSize::Large);
        assert_eq!(PoolSize::choose(false, None, None), PoolSize::Large);
        // no Resizable BAR: the window, up to the threshold
        assert_eq!(PoolSize::choose(false, Some(16_000), Some(246)), PoolSize::Window);
        assert_eq!(PoolSize::choose(false, Some(16_000), Some(0)), PoolSize::Window);
        let limit = crate::vram::SMALL_MAPPABLE_MB;
        assert_eq!(PoolSize::choose(false, Some(16_000), Some(limit - 1)), PoolSize::Window);
        assert_eq!(PoolSize::choose(false, Some(16_000), Some(limit)), PoolSize::Large);
        // little memory wins: these GPUs keep the pool they had
        assert_eq!(PoolSize::choose(true, Some(16_000), Some(16_000)), PoolSize::Small);
        assert_eq!(PoolSize::choose(true, None, Some(246)), PoolSize::Small);
        assert_eq!(PoolSize::choose(false, Some(2048), Some(246)), PoolSize::Small);
        assert_eq!(PoolSize::choose(false, Some(4096), Some(246)), PoolSize::Window);
        // The window pool keeps the small pool's total and the large
        // pool's maximum upload, with two chunks for full-size textures.
        let total = |size: PoolSize| size.chunks().iter().sum::<u64>();
        assert_eq!(total(PoolSize::Window), total(PoolSize::Small));
        assert_eq!(CHUNKS_WINDOW.last(), CHUNKS.last());
        let (_, full) = crate::upload::level_layout(TexelFormat::Rgba8, (0..=11).map(|d| (2048 >> d, 2048 >> d)));
        assert_eq!(CHUNKS_WINDOW.iter().filter(|&&size| size >= full).count(), 2);
        for size in [PoolSize::Large, PoolSize::Small, PoolSize::Window] {
            assert!(size.chunks().is_sorted());
            // (however large the memory: a card with little is asked for smaller pictures)
            assert_eq!(size.most_asked(128 << 20) >= full, size != PoolSize::Small);
            assert_eq!(size.most_asked(8 << 20), 8 << 20);
        }
        assert!(total(PoolSize::Window) << 2 <= 256 << 20);
    }

    fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return None;
        };
        Some(pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device"))
    }

    /// Two large uploads can stay in flight without blocking the next
    /// small ones. A small returned buffer must never serve a larger copy
    /// (GPU test).
    #[test]
    #[ignore]
    fn window_pool_keeps_small_uploads_moving_and_reuses_all_sizes() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, queue)) = device() else { return };
        let pool = ChunkPool::new(&device, PoolSize::Window);
        assert_eq!((pool.bytes(), pool.largest()), (64 << 20, 32 << 20));
        let dst = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: crate::readback::readback_size(16),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        for round in 0..3 {
            let mut held = Vec::new();
            for (i, &size) in CHUNKS_WINDOW.iter().rev().enumerate() {
                if i == 2 {
                    assert!(pool.try_stage(size + 256, |_| panic!("undersized buffer")).is_none());
                }
                let region = pool.try_stage(size, |bytes| bytes.slice(..4).copy_from_slice(&[round + i as u8; 4]));
                held.push(region.expect("a fitting chunk"));
            }
            assert!(pool.try_stage(256, |_| {}).is_none());
            pool.prepare(false, false);
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            for (i, region) in held.iter().enumerate() {
                assert!(region.ready());
                encoder.copy_buffer_to_buffer(region.buffer(), region.offset(), &dst, i as u64 * 4, 4);
            }
            drop(held);
            let emptied = pool.leaving();
            queue.submit([encoder.finish()]);
            emptied.submitted();
            dst.map_async(wgpu::MapMode::Read, .., |r| r.expect("map"));
            device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            {
                let got = dst.get_mapped_range(..).expect("mapped");
                for i in 0..4 {
                    assert_eq!(&got[4 * i..4 * i + 4], &[round + i as u8; 4]);
                }
            }
            dst.unmap();
            // Return the smallest last, regardless of the driver order.
            pool.returned.0.lock().unwrap().sort_by_key(|(c, _)| std::cmp::Reverse(c.size()));
        }
    }

    /// A job writes a large region: the small ones, of the frame or of other
    /// jobs, do not wait for it, and the frame gives a large one up (GPU
    /// test).
    #[test]
    #[ignore]
    fn small_regions_do_not_wait_for_a_large_one() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, _queue)) = device() else { return };
        let pool = ChunkPool::new(&device, PoolSize::Small);
        let _turn = pool.write_turn.lock().expect("turn");
        assert!(pool.try_stage(WITHOUT_TURN + 256, |_| {}).is_none());
        assert!(pool.try_stage(WITHOUT_TURN, |_| {}).is_some());
        std::thread::scope(|s| {
            let write = || pool.stage(WITHOUT_TURN, |_| {}).is_some();
            let jobs: Vec<_> = (0..12).map(|_| s.spawn(write)).collect();
            assert!(jobs.into_iter().all(|job| job.join().expect("job")));
        });
    }

    /// A chunk leaves once every region, and every part of one, is dropped
    /// and nobody writes in it, whatever became of those who did (GPU test).
    #[test]
    #[ignore]
    fn a_chunk_leaves_with_its_last_region() {
        let _gpu = crate::test_gpu::lock();
        let Some((device, _queue)) = device() else { return };
        let pool = ChunkPool::new(&device, PoolSize::Small);
        let region = pool.stage(1024, |_| {}).expect("room");
        for size in [256, WITHOUT_TURN + 256] {
            let write = std::panic::AssertUnwindSafe(|| pool.stage(size, |_| panic!("on purpose")));
            assert!(std::panic::catch_unwind(write).is_err());
        }
        let chunk = region.chunk.clone();
        let counts = || (chunk.writers.load(Ordering::Acquire), chunk.staged.load(Ordering::Acquire));
        assert_eq!(counts(), (0, 1));
        let start = region.offset();
        let mut parts = region.split(&[256, 768]);
        assert_eq!(parts.iter().map(|p| p.offset() - start).collect::<Vec<_>>(), [0, 256]);
        assert_eq!(counts(), (0, 2));
        assert!(!parts[0].ready());
        pool.prepare(false, false);
        assert!(parts[0].ready());
        for left in [1, 0] {
            assert!(pool.leaving().chunks.is_empty());
            parts.pop();
            assert_eq!(counts(), (0, left));
        }
        assert_eq!(pool.leaving().chunks.len(), 1);
    }
}
