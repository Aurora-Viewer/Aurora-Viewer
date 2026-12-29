//! Who holds which part of the staging memory, where it is one buffer in the
//! memory of the PC (host_memory.rs).
//!
//! A job takes a region, writes it, and the frame may copy it at once. The
//! holder drops it when its copy is recorded; it leaves with that frame
//! ([`Leaving`]) and is free again once the GPU is through with it. No region
//! waits for its neighbours, as those of a mapped chunk do (upload.rs).
//!
//! Textures and meshes have a share each ([`Rooms::limit`]). Without one, the
//! two thousand meshes of a known region, all read from the disk in a second,
//! held all the memory, and the textures that came meanwhile had nowhere to
//! be written: their decoding did not even begin.

use crate::arena::RangeAllocator;
use crate::host_memory::HostMemory;
use crate::upload::{STAGE_STILL, STAGE_WAIT, STAGING_ALIGN};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

/// What a region is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    /// Texels, for the streamer or for anything else.
    Texture,
    /// The vertices and the indices of a mesh.
    Mesh,
}

/// A part of the memory, in units of [`STAGING_ALIGN`] bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Region {
    at: u32,
    len: u32,
    of: Use,
}

/// What is free, and what each use holds.
struct Rooms {
    ranges: RangeAllocator,
    held: [u32; 2],
    /// When a region was last taken, or came back.
    moved: Instant,
    /// `Back::ever` when what came back was last looked at.
    seen: u64,
}

impl Rooms {
    /// All of `units`, free.
    fn new(units: u32) -> Self {
        Rooms {
            ranges: RangeAllocator::new(units),
            held: [0; 2],
            moved: Instant::now(),
            seen: 0,
        }
    }

    /// What `of` may hold at most: the other always finds a quarter, or a
    /// half, of the memory.
    fn limit(&self, of: Use) -> u32 {
        let all = self.ranges.capacity();
        match of {
            Use::Texture => all - all / 4,
            Use::Mesh => all / 2,
        }
    }

    /// What `of` can still take, in one region or more.
    fn room(&self, of: Use) -> u32 {
        let free = self.ranges.capacity() - self.ranges.used();
        free.min(self.limit(of).saturating_sub(self.held[of as usize]))
    }

    fn take(&mut self, len: u32, of: Use) -> Option<Region> {
        if len > self.room(of) {
            return None;
        }
        // (the smallest hole that fits: the small regions leave the large
        // holes to the large ones)
        let at = self.ranges.alloc(len)?;
        self.held[of as usize] += len;
        self.moved = Instant::now();
        Some(Region { at, len, of })
    }

    fn give(&mut self, back: impl IntoIterator<Item = Region>) {
        for region in back {
            self.ranges.free(region.at, region.len);
            self.held[region.of as usize] -= region.len;
            self.moved = Instant::now();
        }
    }
}

/// Regions that the GPU is through with, and how many came back since the
/// start.
#[derive(Default)]
struct Back {
    regions: Vec<Region>,
    ever: u64,
}

/// Those, and the signal for the jobs that wait for one.
type Returned = Arc<(Mutex<Back>, Condvar)>;

/// How long a job waits for room when a frame lasts `pace`: what is to be
/// copied takes a frame or two to go, and comes back two or three later.
fn patience(pace: Duration) -> Duration {
    (4 * pace).clamp(STAGE_WAIT, STAGE_STILL)
}

pub(crate) struct HostPool {
    memory: HostMemory,
    rooms: Mutex<Rooms>,
    /// (pushed when wgpu sees a frame done, on the render thread; no other
    /// lock is taken there, and nobody takes another one while it holds this
    /// one)
    returned: Returned,
    /// When a frame last ended, and how long it lasted, in microseconds.
    ended: Mutex<Option<Instant>>,
    pace: AtomicU32,
    /// Regions let go of, for the next frame to take along.
    dropped: Sender<Region>,
}

/// A region written, until it is dropped.
pub(crate) struct Held {
    pool: Arc<HostPool>,
    region: Region,
}

impl Drop for Held {
    fn drop(&mut self) {
        if self.region.len > 0 {
            // (nobody to take it: the renderer is gone, and the memory goes
            // with the last region)
            let _ = self.pool.dropped.send(self.region);
        }
    }
}

impl Held {
    pub fn buffer(&self) -> &wgpu::Buffer {
        self.pool.memory.buffer()
    }

    /// Where it begins in the buffer.
    pub fn offset(&self) -> u64 {
        u64::from(self.region.at) * STAGING_ALIGN
    }

    /// Cuts it into parts that follow each other, of `sizes` bytes (each a
    /// multiple of [`STAGING_ALIGN`]): each comes back by itself.
    pub fn split(mut self, sizes: &[u64]) -> Vec<Held> {
        let whole = self.region;
        assert_eq!(sizes.iter().sum::<u64>(), u64::from(whole.len) * STAGING_ALIGN);
        self.region.len = 0;
        let mut at = whole.at;
        let part = |&size: &u64| {
            let region = Region {
                at,
                len: units(size),
                of: whole.of,
            };
            at += region.len;
            Held {
                pool: self.pool.clone(),
                region,
            }
        };
        sizes.iter().map(part).collect()
    }
}

fn units(bytes: u64) -> u32 {
    bytes.div_ceil(STAGING_ALIGN) as u32
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    // a panic in a job while holding the lock leaves plain data behind
    what.lock().unwrap_or_else(|e| e.into_inner())
}

impl HostPool {
    /// `bytes` of memory, and the regions let go of, for the frames
    /// ([`Self::leaving`]). None where the memory cannot be had.
    pub fn new(device: &wgpu::Device, bytes: u64) -> Option<(Arc<Self>, Receiver<Region>)> {
        let memory = HostMemory::new(device, bytes)?;
        let (dropped, leaving) = channel();
        let rooms = Mutex::new(Rooms::new((memory.bytes() / STAGING_ALIGN) as u32));
        let pool = HostPool {
            memory,
            rooms,
            returned: Returned::default(),
            ended: Mutex::default(),
            pace: AtomicU32::new(0),
            dropped,
        };
        Some((Arc::new(pool), leaving))
    }

    /// At the end of a frame, once its copies are recorded: the regions let go
    /// of since the last one (`dropped`, as [`Self::new`] gave it). Those of
    /// this frame's copies are among them, and those of nobody's.
    pub fn leaving(&self, dropped: &Receiver<Region>) -> Leaving {
        let now = Instant::now();
        if let Some(before) = lock(&self.ended).replace(now) {
            self.pace.store((now - before).as_micros().min(u32::MAX.into()) as u32, Relaxed);
        }
        Leaving {
            regions: dropped.try_iter().collect(),
            returned: self.returned.clone(),
        }
    }

    pub fn bytes(&self) -> u64 {
        self.memory.bytes()
    }

    /// The largest region.
    pub fn largest(&self) -> u64 {
        self.memory.bytes() / 2
    }

    /// The largest mesh written in one region: half of what the meshes may
    /// hold. No level of a mesh is larger where the memory is 128 MB or more
    /// (8 faces of 65,535 vertices make 24 MB).
    pub fn largest_batch(&self) -> u64 {
        self.memory.bytes() / 4
    }

    /// Bytes that `of` can take now in one piece, without waiting (a region has
    /// [`Self::largest`] at most).
    pub fn room(&self, of: Use) -> u64 {
        let mut rooms = lock(&self.rooms);
        self.receive(&mut rooms);
        u64::from(rooms.room(of).min(rooms.ranges.largest())) * STAGING_ALIGN
    }

    #[cfg(test)]
    pub fn age(&self, by: std::time::Duration) {
        lock(&self.rooms).moved -= by;
    }

    fn receive(&self, rooms: &mut Rooms) {
        let regions = {
            let mut back = lock(&self.returned.0);
            rooms.seen = back.ever;
            std::mem::take(&mut back.regions)
        };
        rooms.give(regions);
    }

    /// Takes `size` bytes for `of` and writes them with `fill`. Waits a few
    /// frames for room ([`patience`]), and not at all once nothing has moved
    /// for a while ([`STAGE_STILL`]); None after that, or when `size` is more
    /// than the largest region.
    pub fn stage(self: &Arc<Self>, of: Use, size: u64, fill: impl FnOnce(&mut wgpu::WriteOnly<'_, [u8]>)) -> Option<Held> {
        let region = self.wait_for(units(size), of)?;
        Some(self.write(region, fill))
    }

    /// [`Self::stage`] without waiting, for the frame.
    pub fn try_stage(self: &Arc<Self>, of: Use, size: u64, fill: impl FnOnce(&mut wgpu::WriteOnly<'_, [u8]>)) -> Option<Held> {
        if size > self.largest() {
            return None;
        }
        let region = {
            let mut rooms = self.try_rooms()?;
            self.receive(&mut rooms);
            rooms.take(units(size), of)?
        };
        Some(self.write(region, fill))
    }

    /// A job holds the lock for a microsecond, unless the system stops it
    /// there: the frame does not wait for that.
    fn try_rooms(&self) -> Option<MutexGuard<'_, Rooms>> {
        for _ in 0..200 {
            match self.rooms.try_lock() {
                Ok(rooms) => return Some(rooms),
                Err(TryLockError::Poisoned(e)) => return Some(e.into_inner()),
                Err(TryLockError::WouldBlock) => std::hint::spin_loop(),
            }
        }
        None
    }

    fn wait_for(&self, len: u32, of: Use) -> Option<Region> {
        if len > units(self.largest()) {
            return None;
        }
        let deadline = Instant::now() + patience(Duration::from_micros(self.pace.load(Relaxed).into()));
        loop {
            let (seen, still) = {
                let mut rooms = lock(&self.rooms);
                self.receive(&mut rooms);
                if let Some(region) = rooms.take(len, of) {
                    return Some(region);
                }
                (rooms.seen, rooms.moved + STAGE_STILL)
            };
            let left = deadline.min(still).checked_duration_since(Instant::now());
            let (returned, came_back) = &*self.returned;
            let back = lock(returned);
            // (more than was seen: another job may have collected it already,
            // leaving room and no signal)
            if back.ever == seen {
                // (looked at once more, even at the deadline)
                drop(came_back.wait_timeout(back, left?).unwrap_or_else(|e| e.into_inner()));
            }
        }
    }

    fn write(self: &Arc<Self>, region: Region, fill: impl FnOnce(&mut wgpu::WriteOnly<'_, [u8]>)) -> Held {
        // (it gives its place back however this ends)
        let held = Held {
            pool: self.clone(),
            region,
        };
        // SAFETY: a region has one holder at a time, and is given again only
        // once it is dropped and the frame that may copy it is through the
        // GPU. This one is copied after it is returned below.
        let mut to = unsafe { self.memory.region(held.offset(), u64::from(region.len) * STAGING_ALIGN) };
        fill(&mut to);
        // memory that is not cached gathers the writes in the core: they
        // leave it before anyone hears of the region
        std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
        held
    }
}

/// The regions that a frame takes along, free once the GPU is through with
/// it. A frame that is never submitted keeps them: that happens to a renderer
/// that has failed, whose memory goes with it.
pub(crate) struct Leaving {
    regions: Vec<Region>,
    returned: Returned,
}

impl Leaving {
    /// For another view of the same frame, which copies nothing again.
    pub fn none(&self) -> Self {
        Leaving {
            regions: Vec::new(),
            returned: self.returned.clone(),
        }
    }

    /// Once the frame's copies are submitted.
    pub fn submitted(self, queue: &wgpu::Queue) {
        if self.regions.is_empty() {
            return;
        }
        queue.on_submitted_work_done(move || self.free());
    }

    fn free(self) {
        let (returned, came_back) = &*self.returned;
        {
            let mut back = lock(returned);
            back.ever += self.regions.len() as u64;
            back.regions.extend(self.regions);
        }
        came_back.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The meshes of an arrival cannot take the place of the textures, nor
    /// the other way round.
    #[test]
    fn each_use_has_its_share() {
        let mut rooms = Rooms::new(100);
        let room = |rooms: &Rooms| (rooms.room(Use::Mesh), rooms.room(Use::Texture));
        assert_eq!(room(&rooms), (50, 75));
        let meshes = [30, 20].map(|len| rooms.take(len, Use::Mesh).expect("room"));
        assert!(rooms.take(1, Use::Mesh).is_none());
        assert_eq!(room(&rooms), (0, 50));
        let texture = rooms.take(50, Use::Texture).expect("room");
        assert_eq!(room(&rooms), (0, 0));
        // what comes back is for whoever is under its share
        rooms.give([meshes[0]]);
        assert_eq!(room(&rooms), (30, 25));
        let more = rooms.take(25, Use::Texture).expect("room");
        assert!(rooms.take(1, Use::Texture).is_none());
        assert_eq!(room(&rooms), (5, 0));
        rooms.give([texture, meshes[1], more]);
        assert_eq!(room(&rooms), (50, 75));
        assert_eq!(rooms.ranges.used(), 0);
    }

    /// A region in use holds its own place only: what lies on either side of
    /// it comes back, and serves again as one.
    #[test]
    fn a_region_comes_back_without_its_neighbours() {
        let mut rooms = Rooms::new(100);
        let mut held: Vec<Region> = (0..7).map(|_| rooms.take(10, Use::Texture).expect("room")).collect();
        assert_eq!(held.iter().map(|r| r.at).collect::<Vec<_>>(), [0, 10, 20, 30, 40, 50, 60]);
        let old = held.remove(3);
        rooms.give(held.drain(..3));
        assert_eq!(rooms.take(30, Use::Texture).map(|r| r.at), Some(0));
        rooms.give(held);
        // (40 to 100 is free, and the share leaves 35)
        assert_eq!((rooms.room(Use::Texture), rooms.ranges.largest()), (35, 60));
        assert_eq!(rooms.take(35, Use::Texture).map(|r| r.at), Some(40));
        rooms.give([old]);
        assert_eq!(rooms.take(10, Use::Mesh).map(|r| r.at), Some(30), "the smallest hole that fits");
    }

    /// A job waits for a few frames, however slow they are, and never long.
    #[test]
    fn a_slow_card_is_given_the_time_of_a_few_frames() {
        let ms = Duration::from_millis;
        for (pace, waits) in [(0, 100), (4, 100), (16, 100), (90, 360), (3000, 1000)] {
            assert_eq!(patience(ms(pace)), ms(waits), "{pace} ms a frame");
        }
    }

    /// What was dropped leaves with the next frame, comes back once the GPU
    /// is through with it, and wakes a job that waits (GPU test).
    #[test]
    #[ignore]
    fn a_region_comes_back_with_its_frame() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        let Some((pool, dropped)) = HostPool::new(&device, 16 << 20) else {
            eprintln!("no memory of the PC on this backend: skipped");
            return;
        };
        const MB: u64 = 1 << 20;
        assert_eq!((pool.largest(), pool.largest_batch()), (8 * MB, 4 * MB));
        let stage = |mb: u64| pool.try_stage(Use::Texture, mb * MB, |_| {});
        let first = stage(8).expect("room");
        let mut parts = first.split(&[3 * MB, 5 * MB]);
        assert_eq!((parts[0].offset(), parts[1].offset()), (0, 3 * MB));
        assert_eq!(pool.room(Use::Texture), 4 * MB);
        // a part alone: nothing before its frame, nor before it is through
        parts.pop();
        assert_eq!(pool.room(Use::Texture), 4 * MB);
        let frame = pool.leaving(&dropped);
        assert!(frame.none().regions.is_empty(), "another view gives nothing back");
        assert_eq!((frame.regions.len(), pool.room(Use::Texture)), (1, 4 * MB));
        assert!(pool.leaving(&dropped).regions.is_empty(), "it leaves once");
        std::thread::scope(|s| {
            let waits = s.spawn(|| pool.stage(Use::Texture, 6 * MB, |_| {}).is_some());
            queue.submit([]);
            frame.submitted(&queue);
            device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            assert!(waits.join().expect("job"));
        });
        // (what the job took went at once, and waits for a frame)
        assert_eq!(pool.room(Use::Texture), 3 * MB);
        // the pool goes with its last region
        let still = Arc::downgrade(&pool);
        drop((pool, dropped));
        assert_eq!(still.strong_count(), 1);
        drop(parts);
        assert_eq!(still.strong_count(), 0);
    }
}
