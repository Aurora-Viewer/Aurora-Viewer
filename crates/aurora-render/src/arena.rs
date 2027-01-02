//! GPU memory arenas: one big vertex buffer, one big u16 index buffer and
//! a storage buffer of draw records, all sub-allocated on the CPU side.

use crate::gpu_alloc::{Backoff, fallback_capacities, try_buffer};
use crate::gpu_cull::{CullFace, DirtyChunks, GpuTable, Touched};
use crate::types::{BlendMaterial, DrawRecord, RiggedCoverage, SkinVertex, Vertex};
use crate::upload::{StagedMesh, UploadQueue};
use crate::writes::GpuWrites;
use in_place::{INDEX_BLOCK, InPlace, VERTEX_BLOCK};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

#[cfg_attr(target_os = "macos", allow(dead_code, reason = "Metal gives a buffer all its memory at once"))]
pub(crate) mod in_place;

/// Best-fit range allocator with coalescing (units are elements): the
/// smallest free range that fits, the lowest one among equals, found
/// through an index by length. First fit walked the free ranges in address
/// order: with the ~10,000 holes a region leaves after a few detail-level
/// changes, each allocation cost 9 to 14 µs, twice per face put in the
/// arena (0.2 µs now).
#[derive(Debug)]
pub struct RangeAllocator {
    /// offset -> length
    free: BTreeMap<u32, u32>,
    /// (length, offset) of the same ranges.
    by_len: BTreeSet<(u32, u32)>,
    capacity: u32,
    used: u32,
}

impl RangeAllocator {
    pub fn new(capacity: u32) -> Self {
        let mut a = Self {
            free: BTreeMap::new(),
            by_len: BTreeSet::new(),
            capacity,
            used: 0,
        };
        if capacity > 0 {
            a.insert_free(0, capacity);
        }
        a
    }

    fn insert_free(&mut self, off: u32, len: u32) {
        self.free.insert(off, len);
        self.by_len.insert((len, off));
    }

    fn remove_free(&mut self, off: u32) -> Option<u32> {
        let len = self.free.remove(&off)?;
        self.by_len.remove(&(len, off));
        Some(len)
    }

    pub fn capacity(&self) -> u32 {
        self.capacity
    }

    pub fn used(&self) -> u32 {
        self.used
    }

    /// The free ranges: (offset, length), in order.
    fn holes(&self) -> impl Iterator<Item = (u32, u32)> {
        self.free.iter().map(|(&at, &len)| (at, len))
    }

    /// The longest free range.
    pub fn largest(&self) -> u32 {
        self.by_len.last().map_or(0, |&(len, _)| len)
    }

    /// Only the last hole can be extended in place by growing the buffer.
    fn free_tail(&self) -> u32 {
        match self.free.last_key_value() {
            Some((&off, &len)) if off + len == self.capacity => len,
            _ => 0,
        }
    }

    pub fn alloc(&mut self, len: u32) -> Option<u32> {
        if len == 0 {
            return Some(0);
        }
        let &(flen, off) = self.by_len.range((len, 0)..).next()?;
        self.remove_free(off);
        if flen > len {
            self.insert_free(off + len, flen - len);
        }
        self.used += len;
        Some(off)
    }

    /// Takes this very range, which is free.
    fn take_at(&mut self, off: u32, len: u32) {
        let hole = self.free.range(..=off).next_back().map(|(&at, &all)| (at, all));
        let Some((at, all)) = hole.filter(|&(at, all)| len > 0 && off + len <= at + all) else {
            debug_assert!(false, "{len} at {off} are not free");
            return;
        };
        self.remove_free(at);
        if off > at {
            self.insert_free(at, off - at);
        }
        if off + len < at + all {
            self.insert_free(off + len, at + all - off - len);
        }
        self.used += len;
    }

    pub fn free(&mut self, off: u32, len: u32) {
        if len == 0 {
            return;
        }
        self.used = self.used.saturating_sub(len);
        let mut start = off;
        let mut length = len;
        // merge with previous
        if let Some((&poff, &plen)) = self.free.range(..off).next_back()
            && poff + plen == off
        {
            self.remove_free(poff);
            start = poff;
            length += plen;
        }
        // merge with next
        if let Some(nlen) = self.remove_free(off + len) {
            length += nlen;
        }
        self.insert_free(start, length);
    }

    /// Extend capacity (after the backing buffer grew).
    pub fn grow(&mut self, new_capacity: u32) {
        if new_capacity <= self.capacity {
            return;
        }
        let extra_off = self.capacity;
        let extra_len = new_capacity - self.capacity;
        self.capacity = new_capacity;
        self.used += extra_len; // free() subtracts it again
        self.free(extra_off, extra_len);
    }
}

/// A mesh living in the geometry arena.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MeshAlloc {
    pub vertex_offset: u32,
    pub vertex_count: u32,
    pub index_offset: u32,
    /// Real index count (allocation may be padded to even).
    pub index_count: u32,
}

impl MeshAlloc {
    fn index_alloc_len(&self) -> u32 {
        (self.index_count + 1) & !1
    }
}

/// Necessary space for a streamed level, or available ranges during a
/// failed growth's cooldown. A face needs contiguous ranges in both
/// streams. No upload buffers or references to a mesh are retained.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MeshSpace {
    vertices: u32,
    indices: u32,
    vertex_span: u32,
    index_span: u32,
}

impl MeshSpace {
    /// Counts are per face. Reserve an even number of 16-bit indices
    /// for each face separately, just as GeometryArena::reserve does.
    pub fn from_faces(faces: impl IntoIterator<Item = (u32, u32)>) -> Self {
        let mut space = Self::default();
        for (vertices, indices) in faces {
            if vertices == 0 || indices == 0 {
                continue;
            }
            let indices = indices.saturating_add(1) & !1;
            space.vertices = space.vertices.saturating_add(vertices);
            space.indices = space.indices.saturating_add(indices);
            space.vertex_span = space.vertex_span.max(vertices);
            space.index_span = space.index_span.max(indices);
        }
        space
    }

    fn available(vertices: &RangeAllocator, indices: &RangeAllocator) -> Self {
        Self {
            vertices: vertices.capacity - vertices.used,
            indices: indices.capacity - indices.used,
            vertex_span: vertices.by_len.last().map_or(0, |&(len, _)| len),
            index_span: indices.by_len.last().map_or(0, |&(len, _)| len),
        }
    }

    /// Bytes in both vertex streams and in the padded index ranges.
    pub fn bytes(self) -> u64 {
        u64::from(self.vertices) * (VERTEX_SIZE + SKIN_SIZE) + u64::from(self.indices) * 2
    }

    /// The complete face span in each stream which lacks a contiguous
    /// range. A large enough block from either stream already available
    /// remains usable when the other stream needs a release.
    fn missing(self, mut face: Self) -> Option<Self> {
        if self.vertex_span >= face.vertex_span {
            face.vertices = 0;
            face.vertex_span = 0;
        }
        if self.index_span >= face.index_span {
            face.indices = 0;
            face.index_span = 0;
        }
        (face.vertices != 0 || face.indices != 0).then_some(face)
    }

    /// Reject only impossible fits. The allocator still checks the
    /// actual packing and any changes while the worker is preparing it.
    pub fn admit(&mut self, need: Self) -> bool {
        if need.vertices > self.vertices
            || need.indices > self.indices
            || need.vertex_span > self.vertex_span
            || need.index_span > self.index_span
        {
            return false;
        }
        self.vertices -= need.vertices;
        self.indices -= need.indices;
        true
    }
}

/// Capacity of a full buffer that must take `need` more elements: twice
/// its size, or more until `need` fits, within `max`. None when even `max`
/// leaves no room for it.
fn grown_capacity(old: u32, need: u32, max: u32) -> Option<u32> {
    let mut cap = old.saturating_mul(2).max(1);
    while cap - old < need && cap < u32::MAX {
        cap = cap.saturating_mul(2);
    }
    if cap > max {
        cap = max;
    }
    (cap > old && cap - old >= need).then_some(cap)
}

/// Capacity for a growth ahead of need to `wanted` elements: None when the
/// buffer is already that large, else `wanted` rounded up to whole
/// megabytes of elements (a few sizes, not one per wish), within `max`.
fn ahead_capacity(old: u32, wanted: u32, max: u32) -> Option<u32> {
    if wanted <= old {
        return None;
    }
    const STEP: u32 = 1 << 20;
    let cap = wanted.div_ceil(STEP).saturating_mul(STEP).min(max);
    (cap > old).then_some(cap)
}

/// Geometry counts, in elements. On a small card a previous visit to a
/// crowd must not reserve most of the heap before the first mesh arrives.
/// The two limits together allow 324 MiB for vertices and their parallel
/// skin stream, plus 80 MiB for indices. Actual meshes can still grow both.
struct Stream {
    initial: u32,
    ahead_limit: u32,
    align: u32,
}

const VERTICES: Stream = Stream {
    initial: 2 << 20,
    ahead_limit: 9 << 20,
    align: 1,
};
const INDICES: Stream = Stream {
    initial: 8 << 20,
    ahead_limit: 40 << 20,
    align: 2,
};

/// On a crowded small card, replacing 450 MiB of vertices and skin to add
/// one face can exhaust the new space before the first copy even runs.
/// Give unused ranges time to come back before accepting such a copy.
/// Keep the deadline per stream: growing the indices must not postpone
/// the last resort for vertices, or the other way around.
#[derive(Default)]
struct GrowthDelay {
    exact_after: Option<Instant>,
}

impl GrowthDelay {
    fn allow_exact(&self, retryable: bool, now: Instant) -> bool {
        !retryable || self.exact_after.is_some_and(|at| now >= at)
    }

    fn waiting(&self, growth: &Growth, now: Instant) -> bool {
        growth.defer_exact && self.exact_after.is_some_and(|at| now < at)
    }

    fn defer(&mut self, now: Instant) {
        self.exact_after = Some(now + Duration::from_secs(6));
    }
}

struct Growth {
    sizes: Vec<u32>,
    /// Only when the last candidate is still larger than the request.
    /// Refusing it does not mean the GPU cannot fit a single face.
    defer_exact: bool,
}

impl Growth {
    /// If one stream has already moved, prefer completing the pair to
    /// asking for another (larger) copy of the same stream. A smaller
    /// skin buffer can also use its prefix.
    fn reuse_vertices(&mut self, ranges: &RangeAllocator, physical: u32, need: u32) {
        let old = ranges.capacity();
        if physical > old && need <= physical - old + ranges.free_tail() {
            self.sizes.retain(|&size| size < physical);
            self.sizes.insert(0, physical);
        }
    }
}

impl Stream {
    fn ahead(&self, old: u32, wish: u32, max: u32, pressure: u8) -> u32 {
        let limit = match pressure {
            0 => max,
            1 => max.min(self.ahead_limit),
            _ => return old,
        };
        ahead_capacity(old, wish, limit).unwrap_or(old)
    }

    /// Called only when no free range fits. Keep the early doublings
    /// cheap. Once the stream is large, add half or, under pressure, a
    /// quarter: the copy keeps the whole old buffer alive alongside the
    /// new one. On refusal try half the spare and then the smallest
    /// worthwhile growth, eventually as little as this mesh needs.
    fn growth(&self, ranges: &RangeAllocator, need: u32, max: u32, pressure: u8, allow_exact: bool) -> Option<Growth> {
        let old = ranges.capacity();
        if pressure == 0 {
            return grown_capacity(old, need, max).map(|cap| Growth {
                sizes: fallback_capacities(old, need, cap, self.align),
                defer_exact: false,
            });
        }
        let least = (old - ranges.free_tail()).checked_add(need)?;
        if least > max || least <= old {
            return None;
        }
        let align = |n: u32| n / self.align * self.align;
        let extra = old / if pressure == 1 { 2 } else { 4 };
        let step = align(extra.max(self.initial).min(old));
        let cap = old.saturating_add(step).clamp(least, max);
        // Once beyond the modest card's preallocation limit, amortize
        // each replacement over at least 1/32 of its size (14 MiB on
        // a 450 MiB stream pair). Never trim the request or exceed the
        // device limit. Even the last few elements remain usable.
        let last = if pressure >= 2 && old >= self.ahead_limit && !allow_exact {
            old.saturating_add(align(old / 32)).clamp(least, cap)
        } else {
            least
        };
        let mut sizes = vec![cap, last + align((cap - last) / 2), last];
        sizes.dedup();
        Some(Growth {
            sizes,
            defer_exact: last > least,
        })
    }
}

/// The (vertices, indices) a growth ahead of need may ask for within
/// `allowance` bytes of new buffers: the wish when it fits, else the growth
/// of both buffers scaled down alike (a new buffer is whole, the old one is
/// freed after the copy). A buffer kept at its size is not replaced.
fn ahead_within(vertices: (u32, u32), indices: (u32, u32), allowance: u64) -> (u32, u32) {
    let (vold, vwant) = (vertices.0, vertices.1.max(vertices.0));
    let (iold, iwant) = (indices.0, indices.1.max(indices.0));
    let bytes = |v: u32, i: u32| {
        let vb = if v > vold { v as u64 * (VERTEX_SIZE + SKIN_SIZE) } else { 0 };
        let ib = if i > iold { i as u64 * 2 } else { 0 };
        vb + ib
    };
    if bytes(vwant, iwant) <= allowance {
        return (vwant, iwant);
    }
    // the largest fraction of the growth that fits, by halving
    let mut f = 0.5;
    while f > 1.0 / 64.0 {
        let v = vold + ((vwant - vold) as f64 * f) as u32;
        let i = (iold + ((iwant - iold) as f64 * f) as u32) & !1;
        if bytes(v, i) <= allowance {
            return (v, i);
        }
        f /= 2.0;
    }
    (vold, iold)
}

/// A full buffer normally doubles in size, its content copied on
/// the GPU. What holds the frame then is not the copy (32 MB: 0.2 ms) but
/// the first use of the new buffer: fresh video memory costs about 21 µs
/// per MB the first time anything touches it, the whole buffer at once
/// (22 ms for 1 GB on an RTX 4090; `new_buffer_first_use`, below). Hence
/// the doubling: growing by less, or ahead of need a slice of the copy per
/// frame (tried: same stalls, more of them), allocates more buffers and
/// pays more. Only smaller buffers would make these stalls small, and a
/// draw reads one vertex buffer. What can be done is to pay it while
/// nothing is shown: behind a loading or teleport screen the arena grows
/// at once to what the region needed at the last visit, or ahead of need
/// (`grow_ahead`, driven by the viewer's scene/geometry_need.rs).
///
/// Where the driver lets a buffer get its memory by parts
/// (geometry_memory.rs), none of this happens: the buffers stay, their
/// memory comes and goes by blocks (arena/in_place.rs).
pub struct GeometryArena {
    pub(crate) skin_slots: crate::skin_slots::Slots,
    pub vertex_buffer: wgpu::Buffer,
    /// Parallel stream of `SkinVertex` (same element offsets as vertices).
    pub skin_buffer: wgpu::Buffer,
    pub index_buffer: wgpu::Buffer,
    vertices: RangeAllocator,
    indices: RangeAllocator,
    max_buffer_size: u64,
    /// A growth was refused at the largest buffer: said once.
    full: bool,
    /// A growth failed for want of video memory: when to try again.
    backoff: Backoff,
    vertex_delay: GrowthDelay,
    index_delay: GrowthDelay,
    retryable: bool,
    pressure: u8,
    loading_region: Option<u64>,
    /// An optional reservation failed. Avoid trying the same allocation
    /// every frame of the loading screen. Real meshes still get a try.
    ahead_refused: bool,
    /// Bytes of the buffers made larger since the last
    /// [`Self::take_grown`] (AURORA_PROFILE): fresh video memory.
    grown: u64,
    /// The ranges, where the memory comes in place: those above stay empty,
    /// and nothing of what makes the buffers larger is used.
    in_place: Option<InPlace<crate::geometry_memory::Blocks>>,
}

const VERTEX_SIZE: u64 = std::mem::size_of::<Vertex>() as u64;
const SKIN_SIZE: u64 = std::mem::size_of::<SkinVertex>() as u64;

impl GeometryArena {
    /// For a renderer's device: in place where it was opened for it.
    pub(crate) fn open(device: &wgpu::Device) -> Self {
        Self::grown_in_place(device).unwrap_or_else(|| Self::new(device, device.limits().max_buffer_size.min(1 << 31)))
    }

    fn grown_in_place(device: &wgpu::Device) -> Option<Self> {
        let limits = device.limits();
        let mut most = crate::geometry_memory::most(device)?.min(limits.max_buffer_size).min((1 << 31) - 1);
        let traced = |usage| Self::traced(device, usage);
        if traced(wgpu::BufferUsages::empty()).contains(wgpu::BufferUsages::STORAGE) {
            most = most.min(limits.max_storage_buffer_binding_size);
        }
        let blocks = |block: u32, element: u64| (most / (u64::from(block) * element)) as u32;
        let (vertex_blocks, index_blocks) = (blocks(VERTEX_BLOCK, VERTEX_SIZE), blocks(INDEX_BLOCK, 2));
        let vertices = u64::from(vertex_blocks) * u64::from(VERTEX_BLOCK);
        let indices = u64::from(index_blocks) * u64::from(INDEX_BLOCK);
        let began = Instant::now();
        let (buffers, memory) = crate::geometry_memory::Blocks::new(
            device,
            [
                &Self::desc("vertex arena", vertices * VERTEX_SIZE, traced(wgpu::BufferUsages::VERTEX)),
                &Self::desc("skin arena", vertices * SKIN_SIZE, traced(wgpu::BufferUsages::VERTEX)),
                &Self::desc("index arena", indices * 2, traced(wgpu::BufferUsages::INDEX)),
            ],
        )?;
        let Some(in_place) = InPlace::new(memory, vertex_blocks, index_blocks) else {
            log::warn!("geometry memory: the driver gives it no first block: the arena grows by copies");
            return None;
        };
        log::info!(
            "geometry memory: grows in place, {} MB at first, up to {} of vertices and {} of indices (made in {:.1} ms)",
            in_place.bytes() >> 20,
            (vertices * VERTEX_SIZE) >> 20,
            (indices * 2) >> 20,
            began.elapsed().as_secs_f32() * 1e3
        );
        Some(Self::with(buffers, 0, 0, most, Some(in_place)))
    }

    pub fn new(device: &wgpu::Device, max_buffer_size: u64) -> Self {
        let vcap = VERTICES.initial;
        let icap = INDICES.initial;
        let buffers = [
            Self::make(device, "vertex arena", vcap as u64 * VERTEX_SIZE, wgpu::BufferUsages::VERTEX),
            Self::make(device, "skin arena", vcap as u64 * SKIN_SIZE, wgpu::BufferUsages::VERTEX),
            Self::make(device, "index arena", icap as u64 * 2, wgpu::BufferUsages::INDEX),
        ];
        Self::with(buffers, vcap, icap, max_buffer_size, None)
    }

    fn with(
        [vertex_buffer, skin_buffer, index_buffer]: [wgpu::Buffer; 3],
        vcap: u32,
        icap: u32,
        max_buffer_size: u64,
        in_place: Option<InPlace<crate::geometry_memory::Blocks>>,
    ) -> Self {
        Self {
            skin_slots: Default::default(),
            vertex_buffer,
            skin_buffer,
            index_buffer,
            vertices: RangeAllocator::new(vcap),
            indices: RangeAllocator::new(icap),
            max_buffer_size,
            full: false,
            backoff: Backoff::default(),
            vertex_delay: GrowthDelay::default(),
            index_delay: GrowthDelay::default(),
            retryable: false,
            pressure: 0,
            loading_region: None,
            ahead_refused: false,
            grown: 0,
            in_place,
        }
    }

    /// 0 keeps normal growth, 1 limits preallocation on a modest device,
    /// 2 grows only on demand while the video memory budget is tight.
    /// Existing meshes and draw offsets never move when the level changes.
    pub fn set_pressure(&mut self, pressure: u8) {
        self.pressure = pressure;
        if pressure == 0 {
            self.ahead_refused = false;
        }
        if let Some(in_place) = &mut self.in_place {
            in_place.set_pressure(pressure);
        }
    }

    /// The card has no room for the textures at their size on screen. The
    /// pressure does not always tell: it follows their adaptive limit, which is
    /// off on a card of 3 GB as on a large one, and a crowd fills that card too.
    /// Nor does it for a window behind, which gives its memory back. The memory
    /// that comes in place then holds back as from pressure 1 on.
    pub fn set_short(&mut self, short: bool) {
        if let Some(in_place) = &mut self.in_place {
            in_place.set_short(short);
        }
    }

    /// A refusal lasts for one covered visit. Leave demand-driven growth's
    /// own memory backoff intact when the screen or destination changes.
    pub fn set_loading_region(&mut self, region: Option<u64>) {
        if self.loading_region != region {
            self.loading_region = region;
            self.ahead_refused = false;
        }
    }

    /// Only enable around uploads the caller can discard and retry in
    /// full. Other geometry (e.g. a prim or an avatar morph) needs the
    /// exact fallback immediately, even while a streamed mesh is waiting.
    pub fn set_retryable(&mut self, retryable: bool) {
        self.retryable = retryable;
    }

    /// Bytes of the buffers made larger since the last call (AURORA_PROFILE).
    pub fn take_grown(&mut self) -> u64 {
        match &mut self.in_place {
            Some(in_place) => in_place.take_grown(),
            None => std::mem::take(&mut self.grown),
        }
    }

    /// Once a frame, its meshes placed: what this frame, which has these
    /// `uploads`, does to the memory of the geometry. From then on the arena's
    /// buffers are those that it draws from.
    pub(crate) fn end_frame(&mut self, uploads: &mut crate::upload::FrameUploads) {
        let Some(in_place) = &mut self.in_place else { return };
        let now = Instant::now();
        let left = in_place.end_frame(now);
        let over = in_place.go_over();
        if crate::renderer::profile()
            && let Some(blocks) = in_place.tell(now)
        {
            log::info!("geometry blocks: {blocks}");
        }
        uploads.blocks = in_place.memory.leaving(left);
        uploads.go_over = over.map(|parts| {
            let buffers = [&mut self.vertex_buffer, &mut self.skin_buffer, &mut self.index_buffer];
            in_place.memory.go_over(buffers, parts)
        });
    }

    fn make(device: &wgpu::Device, label: &str, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
        device.create_buffer(&Self::desc(label, size, Self::traced(device, usage)))
    }

    fn try_make(device: &wgpu::Device, label: &str, size: u64, usage: wgpu::BufferUsages) -> Result<wgpu::Buffer, String> {
        try_buffer(device, &Self::desc(label, size, Self::traced(device, usage)))
            .map_err(|why| format!("{label} requested_bytes={size}, {why}"))
    }

    /// The ray-traced shadows build their bottom levels from the arena and
    /// pose the avatars from it in a compute pass (rt_shadows.rs): the
    /// buffers say so when the device traces.
    fn traced(device: &wgpu::Device, usage: wgpu::BufferUsages) -> wgpu::BufferUsages {
        if device.features().contains(crate::rt_shadows::FEATURES) {
            usage | wgpu::BufferUsages::BLAS_INPUT | wgpu::BufferUsages::STORAGE
        } else {
            usage
        }
    }

    fn desc(label: &str, size: u64, usage: wgpu::BufferUsages) -> wgpu::BufferDescriptor<'_> {
        wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage: usage | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        }
    }

    /// Its memory comes by blocks, never twice the same for a while
    /// (arena/in_place.rs).
    pub fn grows_in_place(&self) -> bool {
        self.in_place.is_some()
    }

    /// Its video memory.
    pub fn bytes(&self) -> u64 {
        match &self.in_place {
            Some(in_place) => in_place.bytes(),
            None => self.vertex_buffer.size() + self.skin_buffer.size() + self.index_buffer.size(),
        }
    }

    /// Those of them that go back in a moment: some meshes are there twice
    /// (arena/in_place/squeeze.rs).
    pub fn passing_bytes(&self) -> u64 {
        crate::geometry_memory::passing()
    }

    /// What the meshes take of it.
    pub fn used_bytes(&self) -> u64 {
        match &self.in_place {
            Some(in_place) => in_place.used_bytes(),
            None => {
                let (vertices, indices) = self.used();
                vertices * (VERTEX_SIZE + SKIN_SIZE) + indices * 2
            }
        }
    }

    pub fn used(&self) -> (u64, u64) {
        match &self.in_place {
            Some(in_place) => in_place.used(),
            None => (self.vertices.used() as u64, self.indices.used() as u64),
        }
    }

    /// The arena cannot grow any more: the meshes it has no room for are
    /// not drawn, which the log must say (once).
    fn refused(&mut self, what: &str, bytes: u64) {
        if !std::mem::replace(&mut self.full, true) {
            log::warn!(
                "{what} arena full at {} MB, the largest buffer of this GPU: the meshes it has no room for are not drawn",
                bytes / (1024 * 1024)
            );
        }
    }

    /// The capacities (vertices, indices) the arena holds.
    pub fn capacity(&self) -> (u32, u32) {
        match &self.in_place {
            Some(in_place) => in_place.capacity(),
            None => (self.vertices.capacity(), self.indices.capacity()),
        }
    }

    fn available(&self) -> MeshSpace {
        match &self.in_place {
            Some(in_place) => in_place.available(),
            None => MeshSpace::available(&self.vertices, &self.indices),
        }
    }

    /// If this face would force growth, report what a single unused
    /// geometry must give back to avoid it. Reserve is still authoritative.
    pub fn missing_for_face(&self, vertices: u32, indices: u32) -> Option<MeshSpace> {
        self.available().missing(MeshSpace::from_faces([(vertices, indices)]))
    }

    /// A failed growth blocks both streams for a short time. Only in
    /// that interval can we rule out a retry from the free ranges alone.
    pub fn retry_room(&self, now: Instant) -> Option<MeshSpace> {
        let refused = match &self.in_place {
            Some(in_place) => in_place.refused(now),
            None => !self.backoff.ready(now),
        };
        refused.then(|| self.available())
    }

    /// The last face stopped waiting for its block. Only the ticket for
    /// that face can claim the corresponding grant.
    pub fn take_missed_mesh_wait(&mut self) -> Option<Instant> {
        self.in_place.as_mut()?.take_missed_wait()
    }

    /// One actual release can bring the first growth retry forward.
    pub(crate) fn targets_returned(&mut self, now: Instant, released: Instant) -> bool {
        self.in_place
            .as_mut()
            .is_some_and(|arena| arena.targets_returned(now, || crate::gpu_alloc::full_since().is_some_and(|full| full <= released)))
    }

    /// The block arrived after the wait, without an intervening refusal.
    pub fn late_mesh_grant(&self) -> Option<Instant> {
        let wait = self.in_place.as_ref()?.late_grant()?;
        crate::gpu_alloc::full_since().is_none_or(|full| full < wait).then_some(wait)
    }

    fn max_vertices(&self) -> u32 {
        (self.max_buffer_size / VERTEX_SIZE).min(u32::MAX as u64) as u32
    }

    fn max_indices(&self) -> u32 {
        (self.max_buffer_size / 2).min(u32::MAX as u64) as u32 & !1
    }

    fn grow_vertices(&mut self, device: &wgpu::Device, writes: &mut GpuWrites, uploads: &mut UploadQueue, need: u32) -> bool {
        let now = Instant::now();
        if !self.backoff.ready(now) {
            return false;
        }
        let old = self.vertices.capacity();
        let Some(mut growth) = VERTICES.growth(
            &self.vertices,
            need,
            self.max_vertices(),
            self.pressure,
            self.vertex_delay.allow_exact(self.retryable, now),
        ) else {
            self.refused("vertex", old as u64 * VERTEX_SIZE);
            return false;
        };
        if self.vertex_delay.waiting(&growth, now) {
            return false;
        }
        let physical = (self.vertex_buffer.size() / VERTEX_SIZE) as u32;
        growth.reuse_vertices(&self.vertices, physical, need);
        let mut why = String::new();
        let last = growth.sizes.last().copied();
        for c in growth.sizes {
            // Try all smaller pairs first. Only keep a modest extension
            // when the second allocation of the last pair failed.
            let split = self.retryable && self.pressure > 0 && physical == old && Some(c) == last && c - old <= old / 16;
            match self.grow_vertices_to(device, writes, uploads, c, split) {
                Ok(()) => {
                    self.backoff.succeeded();
                    return true;
                }
                Err(e) => why = e,
            }
        }
        if growth.defer_exact {
            self.vertex_delay.defer(now);
        } else {
            self.growth_failed("vertex", old as u64 * VERTEX_SIZE, &why, now);
        }
        false
    }

    /// A growth failed at every size attempted this time: the
    /// arena keeps its buffers (an invalid one in their place failed every
    /// write after it), the meshes that do not fit are not drawn, and the
    /// growth is tried again a little later.
    fn growth_failed(&mut self, what: &str, bytes: u64, why: &str, now: Instant) {
        if !self.backoff.waiting() {
            log::warn!(
                "{what} arena could not grow past {} MiB ({why}), preserving live ranges and deferring meshes that do not fit",
                bytes / (1024 * 1024)
            );
        }
        self.backoff.failed(now);
    }

    fn grow_vertices_to(
        &mut self,
        device: &wgpu::Device,
        writes: &mut GpuWrites,
        uploads: &mut UploadQueue,
        new_cap: u32,
        split: bool,
    ) -> Result<(), String> {
        self.replace_streams(device, writes, uploads, new_cap, split, |label, size| {
            Self::try_make(device, label, size, wgpu::BufferUsages::VERTEX)
        })
    }

    /// The allocator exposes only the prefix present in *both* streams.
    /// On a small GPU the two new buffers may each fit, but not together
    /// with both old buffers. If the skin allocation fails on the last
    /// attempt, retire the old vertices in this frame and leave the old
    /// skin in use. The next attempt can then replace just the skin.
    fn replace_streams(
        &mut self,
        device: &wgpu::Device,
        writes: &mut GpuWrites,
        uploads: &mut UploadQueue,
        new_cap: u32,
        split: bool,
        mut make: impl FnMut(&'static str, u64) -> Result<wgpu::Buffer, String>,
    ) -> Result<(), String> {
        let old = self.vertices.capacity();
        let bytes = u64::from(new_cap) * VERTEX_SIZE;
        let vertices = if self.vertex_buffer.size() < bytes {
            Some(make("vertex arena", bytes)?)
        } else {
            None
        };
        let skin = make("skin arena", u64::from(new_cap) * SKIN_SIZE);
        if skin.is_err() && (!split || vertices.is_none()) {
            return skin.map(drop);
        }
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("grow vb") });
        if let Some(buffer) = &vertices {
            enc.copy_buffer_to_buffer(&self.vertex_buffer, 0, buffer, 0, u64::from(old) * VERTEX_SIZE);
        }
        if let Ok(buffer) = &skin {
            enc.copy_buffer_to_buffer(&self.skin_buffer, 0, buffer, 0, u64::from(old) * SKIN_SIZE);
        }
        // Keep the copies after all CPU writes and staged uploads that
        // targeted the previous buffers, even if only one stream moves.
        uploads.flush(writes, Some(enc));
        if let Some(buffer) = vertices {
            self.grown += buffer.size();
            self.vertex_buffer = buffer;
        }
        let skin = skin.inspect_err(|_| {
            log::info!("vertex arena copied ahead of skin, keeping {old} usable vertices until the next growth");
        })?;
        self.grown += skin.size();
        self.skin_buffer = skin;
        self.vertices.grow(new_cap);
        self.vertex_delay = GrowthDelay::default();
        log::info!("vertex arena grown to {} MB", bytes / (1024 * 1024));
        Ok(())
    }

    fn grow_indices(&mut self, device: &wgpu::Device, writes: &mut GpuWrites, uploads: &mut UploadQueue, need: u32) -> bool {
        let now = Instant::now();
        if !self.backoff.ready(now) {
            return false;
        }
        let old = self.indices.capacity();
        let Some(growth) = INDICES.growth(
            &self.indices,
            need,
            self.max_indices(),
            self.pressure,
            self.index_delay.allow_exact(self.retryable, now),
        ) else {
            self.refused("index", old as u64 * 2);
            return false;
        };
        if self.index_delay.waiting(&growth, now) {
            return false;
        }
        let mut why = String::new();
        for c in growth.sizes {
            match self.grow_indices_to(device, writes, uploads, c) {
                Ok(()) => {
                    self.backoff.succeeded();
                    return true;
                }
                Err(e) => why = e,
            }
        }
        if growth.defer_exact {
            self.index_delay.defer(now);
        } else {
            self.growth_failed("index", old as u64 * 2, &why, now);
        }
        false
    }

    fn grow_indices_to(
        &mut self,
        device: &wgpu::Device,
        writes: &mut GpuWrites,
        uploads: &mut UploadQueue,
        new_cap: u32,
    ) -> Result<(), String> {
        let old = self.indices.capacity();
        let nb = Self::try_make(device, "index arena", new_cap as u64 * 2, wgpu::BufferUsages::INDEX)?;
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("grow ib") });
        enc.copy_buffer_to_buffer(&self.index_buffer, 0, &nb, 0, old as u64 * 2);
        uploads.flush(writes, Some(enc));
        self.grown += nb.size();
        self.index_buffer = nb;
        self.indices.grow(new_cap);
        self.index_delay = GrowthDelay::default();
        log::info!("index arena grown to {} MB", new_cap as u64 * 2 / (1024 * 1024));
        Ok(())
    }

    /// Grow the arena now, while nothing it costs can be seen (a loading or
    /// teleport screen), so that it holds `vertices` and `indices` without
    /// growing again in the middle of the scene: each buffer is replaced at
    /// most once, by one of the size asked for, within the largest buffer
    /// of the GPU and the `allowance` bytes the video memory budget leaves
    /// (when the driver reports one). Nothing happens for a buffer that is
    /// already as large, nor when its allocation fails: the arena then
    /// grows on need, as without this; nor where it grows in place, which
    /// costs nothing in the middle of the scene. Returns whether a buffer
    /// was replaced.
    pub fn grow_ahead(
        &mut self,
        device: &wgpu::Device,
        writes: &mut GpuWrites,
        uploads: &mut UploadQueue,
        vertices: u32,
        indices: u32,
        allowance: Option<u64>,
    ) -> bool {
        if self.in_place.is_some() || self.pressure != 0 && (self.ahead_refused || !self.backoff.ready(Instant::now())) {
            return false;
        }
        // Budget the actual rounded/capped buffers, not the smaller wish:
        // rounding after the budget check could exceed its allowance by
        // almost a million vertices plus their skin stream.
        let vertices = VERTICES.ahead(self.vertices.capacity(), vertices, self.max_vertices(), self.pressure);
        let indices = INDICES.ahead(self.indices.capacity(), indices & !1, self.max_indices(), self.pressure);
        let (vertices, indices) = match allowance {
            Some(bytes) => ahead_within((self.vertices.capacity(), vertices), (self.indices.capacity(), indices & !1), bytes),
            None => (vertices, indices & !1),
        };
        let mut grown = false;
        if vertices > self.vertices.capacity() {
            match self.grow_vertices_to(device, writes, uploads, vertices, false) {
                Ok(()) => grown = true,
                Err(e) => {
                    self.ahead_refused = self.pressure != 0;
                    log::warn!(
                        "vertex arena not grown ahead to {} MB ({e}): it grows on need",
                        vertices as u64 * VERTEX_SIZE / (1024 * 1024)
                    );
                }
            }
        }
        if indices > self.indices.capacity() {
            match self.grow_indices_to(device, writes, uploads, indices) {
                Ok(()) => grown = true,
                Err(e) => {
                    self.ahead_refused = self.pressure != 0;
                    log::warn!(
                        "index arena not grown ahead to {} MB ({e}): it grows on need",
                        indices as u64 * 2 / (1024 * 1024)
                    );
                }
            }
        }
        grown
    }

    /// Vertex and index ranges for a mesh, growing the arena when full.
    /// `skinned`: it fills the second stream.
    fn reserve(
        &mut self,
        device: &wgpu::Device,
        writes: &mut GpuWrites,
        uploads: &mut UploadQueue,
        vcount: u32,
        skinned: bool,
        icount: u32,
    ) -> Option<MeshAlloc> {
        if let Some(in_place) = &mut self.in_place {
            return in_place.reserve(vcount, skinned, icount, self.retryable);
        }
        let ialloc = (icount + 1) & !1;
        let voff = match self.vertices.alloc(vcount) {
            Some(o) => o,
            None => {
                if !self.grow_vertices(device, writes, uploads, vcount) {
                    return None;
                }
                self.vertices.alloc(vcount)?
            }
        };
        let ioff = match self.indices.alloc(ialloc) {
            Some(o) => o,
            None => {
                if !self.grow_indices(device, writes, uploads, ialloc) {
                    self.vertices.free(voff, vcount);
                    return None;
                }
                match self.indices.alloc(ialloc) {
                    Some(o) => o,
                    None => {
                        self.vertices.free(voff, vcount);
                        return None;
                    }
                }
            }
        };
        Some(MeshAlloc {
            vertex_offset: voff,
            vertex_count: vcount,
            index_offset: ioff,
            index_count: icount,
        })
    }

    /// Upload a mesh. Indices are relative to the mesh's first vertex.
    pub fn alloc(
        &mut self,
        device: &wgpu::Device,
        writes: &mut GpuWrites,
        uploads: &mut UploadQueue,
        vertices: &[Vertex],
        skin: Option<&[SkinVertex]>,
        indices: &[u16],
    ) -> Option<MeshAlloc> {
        if vertices.is_empty() || indices.is_empty() || vertices.len() > u32::MAX as usize / 2 {
            return None;
        }
        let skin = skin.filter(|skin| skin.len() == vertices.len());
        let icount = indices.len() as u32;
        let m = self.reserve(device, writes, uploads, vertices.len() as u32, skin.is_some(), icount)?;
        let (voff, ioff) = (m.vertex_offset, m.index_offset);
        writes.write_buffer(&self.vertex_buffer, voff as u64 * VERTEX_SIZE, bytemuck::cast_slice(vertices));
        if let Some(sk) = skin {
            writes.write_buffer(&self.skin_buffer, voff as u64 * SKIN_SIZE, bytemuck::cast_slice(sk));
        }
        if icount % 2 == 1 {
            let mut padded = Vec::with_capacity(m.index_alloc_len() as usize);
            padded.extend_from_slice(indices);
            padded.push(*indices.last().unwrap_or(&0));
            writes.write_buffer(&self.index_buffer, ioff as u64 * 2, bytemuck::cast_slice(&padded));
        } else {
            writes.write_buffer(&self.index_buffer, ioff as u64 * 2, bytemuck::cast_slice(indices));
        }
        Some(m)
    }

    /// Upload a mesh staged by a background job (its region must be
    /// ready): the copies are recorded in the frame's upload encoder.
    pub fn alloc_staged(
        &mut self,
        device: &wgpu::Device,
        writes: &mut GpuWrites,
        uploads: &mut UploadQueue,
        mesh: &StagedMesh,
    ) -> Option<MeshAlloc> {
        let m = self.reserve(device, writes, uploads, mesh.vertex_count, mesh.skinned, mesh.index_count)?;
        let [vertices, skin, indices] = mesh.ranges();
        let voff = m.vertex_offset as u64;
        uploads.copy_to_buffer(device, &mesh.data, vertices, &self.vertex_buffer, voff * VERTEX_SIZE);
        uploads.copy_to_buffer(device, &mesh.data, skin, &self.skin_buffer, voff * SKIN_SIZE);
        uploads.copy_to_buffer(device, &mesh.data, indices, &self.index_buffer, m.index_offset as u64 * 2);
        Some(m)
    }

    pub fn free(&mut self, m: MeshAlloc) {
        self.skin_slots.forget(m);
        if let Some(in_place) = &mut self.in_place {
            return in_place.free(m);
        }
        self.vertices.free(m.vertex_offset, m.vertex_count);
        self.indices.free(m.index_offset, m.index_alloc_len());
    }
}

/// Elements per block of [`Blocks`]: 1 MB of draw records, a multiple of
/// the dirty chunks (`gpu_cull::CHUNK`).
const BLOCK: usize = 4096;

/// A growable array stored in blocks of [`BLOCK`] elements: it grows by
/// whole blocks and never moves what it holds. As one `Vec`, the mirror of
/// the draw records was copied whole each time it doubled (4, 8, 16 MB on
/// the main thread, in the middle of the scene sync, while a region
/// arrives).
struct Blocks<T> {
    blocks: Vec<Vec<T>>,
    len: usize,
}

impl<T> Blocks<T> {
    fn new() -> Self {
        Blocks {
            blocks: Vec::new(),
            len: 0,
        }
    }

    fn len(&self) -> usize {
        self.len
    }

    fn push(&mut self, v: T) {
        if self.len.is_multiple_of(BLOCK) {
            self.blocks.push(Vec::with_capacity(BLOCK));
        }
        if let Some(b) = self.blocks.last_mut() {
            b.push(v);
            self.len += 1;
        }
    }

    fn get(&self, i: usize) -> Option<&T> {
        self.blocks.get(i / BLOCK)?.get(i % BLOCK)
    }

    fn get_mut(&mut self, i: usize) -> Option<&mut T> {
        self.blocks.get_mut(i / BLOCK)?.get_mut(i % BLOCK)
    }

    /// The elements `a..b` as contiguous runs (first index, slice): one per
    /// block the range crosses.
    fn runs(&self, a: usize, b: usize) -> impl Iterator<Item = (usize, &[T])> {
        let b = b.min(self.len);
        let mut at = a;
        std::iter::from_fn(move || {
            if at >= b {
                return None;
            }
            let block = at / BLOCK;
            let end = b.min((block + 1) * BLOCK);
            let run = (at, &self.blocks[block][at % BLOCK..end - block * BLOCK]);
            at = end;
            Some(run)
        })
    }
}

/// Storage buffer of `DrawRecord`s with a CPU mirror; only the changed
/// records are uploaded (`DirtyChunks`).
/// Each record also has a `CullFace` (GPU draw lists, gpu_cull.rs), reset
/// when the record is allocated or freed: only object faces set one.
pub struct RecordStore {
    pub(crate) skin_products: crate::skin_products::Products,
    pub buffer: wgpu::Buffer,
    /// Each record's model matrix as the last frame drew it (one matrix per
    /// record slot, the same capacity as `buffer`): the motion vectors
    /// compare it with the current one. The renderer gathers it from the
    /// records at the end of each frame (`motion_history.rs`); a record
    /// handed out (a new slot or a freed one) starts with its own model, so
    /// it does not seem to come from where the slot's last record was.
    pub prev_models: wgpu::Buffer,
    /// Records handed out since the last `flush` (their `prev_models` seed).
    fresh: Vec<u32>,
    /// GPU culling entry of each record (its face, when it is an object's).
    pub faces: GpuTable<CullFace>,
    mirror: Blocks<DrawRecord>,
    /// Reading the full records in attachment order every frame can fetch
    /// a cache line per face. Only alloc and set change the tint or effect.
    coverage: Vec<RiggedCoverage>,
    /// Keep the base texture slot alongside the material. Streaming can
    /// replace its placeholder without a record write.
    blend_material: Vec<(BlendMaterial, u32)>,
    free: Vec<u32>,
    dirty: DirtyChunks,
    /// The records that changed, for `take_changed`.
    touched: Touched,
    /// The objects whose faces or records changed in a way that can change
    /// the shadow they cast ([`casts_alike`]), for `take_casters`: the kept
    /// projector maps draw them again (held_projectors.rs). Apart from
    /// `touched`, which only one can read.
    casters: Touched,
    /// Per record, the texture its shadow goes through ([`cast_texture`]),
    /// or `NO_CAST_TEXTURE`.
    cast_texture: Vec<u32>,
    /// Those textures: how many records each, and the revision of its
    /// texels last seen (`mark_retextured`).
    cast_textures: BTreeMap<u32, (u32, u64)>,
    /// `mark_retextured`'s list, kept for its room.
    retextured: Vec<u32>,
    live: u32,
    /// Set when the buffer was reallocated (bind group must be rebuilt).
    pub generation: u64,
    /// Bytes sent by the last `flush` (AURORA_PROFILE summary).
    pub uploaded: u64,
    /// Bytes of the buffers the last `flush` made larger (AURORA_PROFILE).
    pub grown: u64,
    /// The buffer could not grow (video memory full): when to try again.
    backoff: Backoff,
}

/// `RecordStore::cast_texture` of a record whose shadow goes through none.
const NO_CAST_TEXTURE: u32 = u32::MAX;

/// The texture whose alpha the shadow of `rec` goes through, if any: the
/// one `fs_shadow` (object.wgsl) samples, for a masked or blended record.
fn cast_texture(rec: &DrawRecord) -> Option<u32> {
    use crate::types::flags::{ALPHA_BLEND, ALPHA_MASK};
    (rec.flags[0] & (ALPHA_MASK | ALPHA_BLEND) != 0).then_some(rec.tex[0])
}

/// Whether two states of a record cast the same shadow from the same
/// geometry: all that the shadow passes read of it is equal (object.wgsl
/// `vs_shadow`, `fs_shadow`: its place, what its alpha lets through and how
/// that moves, its fade between two levels), whatever its colour, its
/// shine, its glow and its other maps became. A light that blinks in a
/// projector's beam then leaves that projector's kept map alone.
pub(crate) fn casts_alike(a: &DrawRecord, b: &DrawRecord) -> bool {
    a.model == b.model
        && a.base_color[3] == b.base_color[3]
        && a.uv_st == b.uv_st
        && a.params == b.params
        && a.tex[0] == b.tex[0]
        && a.flags == b.flags
        && a.anim == b.anim
        && a.anim_xf == b.anim_xf
        && a.portal_clip == b.portal_clip
        && a.identity[3] == b.identity[3]
}

impl RecordStore {
    pub fn new(device: &wgpu::Device) -> Self {
        let cap = 16384usize;
        Self {
            buffer: Self::make(device, cap),
            skin_products: crate::skin_products::Products::new(device),
            prev_models: device.create_buffer(&Self::prev_desc(cap)),
            fresh: Vec::new(),
            faces: GpuTable::new(device, "cull faces", cap, CullFace::NONE),
            mirror: Blocks::new(),
            coverage: Vec::new(),
            blend_material: Vec::new(),
            free: Vec::new(),
            dirty: DirtyChunks::default(),
            touched: Touched::default(),
            casters: Touched::default(),
            cast_texture: Vec::new(),
            cast_textures: BTreeMap::new(),
            retextured: Vec::new(),
            live: 0,
            generation: 0,
            uploaded: 0,
            grown: 0,
            backoff: Backoff::default(),
        }
    }

    fn make(device: &wgpu::Device, cap: usize) -> wgpu::Buffer {
        device.create_buffer(&Self::desc(cap))
    }

    fn desc(cap: usize) -> wgpu::BufferDescriptor<'static> {
        wgpu::BufferDescriptor {
            label: Some("draw records"),
            size: (cap * std::mem::size_of::<DrawRecord>()) as u64,
            // COPY_SRC: a grown buffer takes over this one's records by a GPU copy
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        }
    }

    fn prev_desc(cap: usize) -> wgpu::BufferDescriptor<'static> {
        wgpu::BufferDescriptor {
            label: Some("previous models"),
            size: (cap * 64) as u64,
            // COPY_SRC: a grown buffer takes over this one's matrices
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        }
    }

    /// Both tables are bound in full. A successful allocation alone does
    /// not establish that its storage binding is within the device limit.
    /// Probe the pair before replacing either working buffer.
    fn grown_buffers(&self, device: &wgpu::Device) -> Result<(wgpu::Buffer, wgpu::Buffer), String> {
        let limits = device.limits();
        let limit = limits.max_buffer_size.min(limits.max_storage_buffer_binding_size);
        let size = std::mem::size_of::<DrawRecord>();
        let max_cap = (limit / size.max(64) as u64).min(u32::MAX as u64) as usize;
        let needed = self.mirror.len();
        if needed > max_cap {
            return Err(format!("{needed} records exceed the storage binding capacity of {max_cap}"));
        }
        let cap = needed.checked_next_power_of_two().unwrap_or(max_cap).min(max_cap);
        let old = (self.buffer.size() as usize / size) as u32;
        let mut failure = String::new();
        for cap in fallback_capacities(old, needed as u32 - old, cap as u32, 1) {
            match try_buffer(device, &Self::desc(cap as usize))
                .and_then(|grown| try_buffer(device, &Self::prev_desc(cap as usize)).map(|prev| (grown, prev)))
            {
                Ok(pair) => return Ok(pair),
                Err(e) => failure = e,
            }
        }
        Err(failure)
    }

    pub fn live(&self) -> u32 {
        self.live
    }

    /// Record ids in use or freed (ids are below this).
    pub fn slot_count(&self) -> usize {
        self.mirror.len()
    }

    /// The GPU can only draw the records that fit. The face table is
    /// sparse, indexed by record id, and may end before a CPU-only draw.
    /// Both buffers can grow independently.
    pub(crate) fn gpu_slots(&self) -> (usize, usize) {
        let capacity = self.buffer.size() as usize / std::mem::size_of::<DrawRecord>();
        let records = self.slot_count().min(capacity);
        (records, self.faces.gpu_len().min(records))
    }

    /// Like alloc, but prepare the palette once per frame for dense rigged
    /// faces. A copied record never inherits another record's allocation.
    pub fn alloc_rigged(&mut self, rec: DrawRecord, joints: u32) -> u32 {
        let id = self.alloc(rec);
        if let Some(slot) = self.mirror.get_mut(id as usize) {
            self.skin_products.attach(slot, joints);
        }
        id
    }

    pub fn alloc(&mut self, mut rec: DrawRecord) -> u32 {
        rec.identity[2] &= DrawRecord::MARKS;
        self.live += 1;
        if let Some(id) = self.free.pop() {
            self.set(id, rec);
            self.put_face(id as usize, CullFace::NONE);
            self.fresh.push(id);
            return id;
        }
        let id = self.mirror.len() as u32;
        self.coverage.push(RiggedCoverage::of(&rec));
        self.blend_material.push((BlendMaterial::of(&rec), rec.tex[0]));
        self.cast_texture.push(NO_CAST_TEXTURE);
        self.casts_through(id as usize, cast_texture(&rec));
        self.mirror.push(rec);
        self.mark(id as usize);
        self.fresh.push(id);
        id
    }

    /// Record `id` for the same face built again (its material or its
    /// geometry changed): `rec` as a record handed out has it (`alloc`, and
    /// `alloc_rigged` with `joints`), in the slot the face had. What follows
    /// a face by its record from one frame to the next keeps following it:
    /// the ray tracer's still faces (rt_shadows.rs), whose geometry would
    /// otherwise be shaded with the record of another face until they are
    /// built again, and the motion vectors, which keep the model of a frame
    /// ago unless the record is placed another way now.
    pub fn renew(&mut self, id: u32, mut rec: DrawRecord, joints: Option<u32>) {
        use crate::types::flags::{ANCHORED, SKINNED};
        let Some(slot) = self.mirror.get_mut(id as usize) else {
            return;
        };
        let placed_as_before = (slot.flags[0] ^ rec.flags[0]) & (ANCHORED | SKINNED) == 0 && slot.flags[1] == rec.flags[1];
        self.skin_products.detach(slot);
        rec.identity[2] &= DrawRecord::MARKS;
        self.set(id, rec);
        self.put_face(id as usize, CullFace::NONE);
        if !placed_as_before {
            self.fresh.push(id);
        }
        if let (Some(joints), Some(slot)) = (joints, self.mirror.get_mut(id as usize)) {
            self.skin_products.attach(slot, joints);
        }
    }

    fn mark(&mut self, idx: usize) {
        self.mark_as(idx, true);
    }

    /// `casts`: the change can change the shadow the record's face casts.
    fn mark_as(&mut self, idx: usize, casts: bool) {
        self.dirty.mark(idx);
        self.touched.mark(idx);
        if !casts {
            return;
        }
        let Some(&face) = self.faces.get(idx) else {
            return;
        };
        self.mark_caster(face.object);
        // (its record may have become one whose shadow moves, or stopped)
        let told = self.animated(idx, face);
        if told != face {
            self.faces.set(idx, told);
        }
    }

    /// `face` with `FACE_ANIMATED` as the record it is drawn with says: a
    /// masked or blended face whose texture animation moves what its shadow
    /// lets through (`gpu_cull::stands_still`).
    fn animated(&self, id: usize, mut face: CullFace) -> CullFace {
        use crate::types::flags::{ALPHA_BLEND, ALPHA_MASK, TEX_ANIM};
        let moves = face.object != crate::gpu_cull::NO_OBJECT
            && self
                .mirror
                .get(id)
                .is_some_and(|rec| rec.flags[0] & TEX_ANIM != 0 && rec.flags[0] & (ALPHA_MASK | ALPHA_BLEND) != 0);
        face.bits = (face.bits & !crate::gpu_cull::FACE_ANIMATED) | if moves { crate::gpu_cull::FACE_ANIMATED } else { 0 };
        face
    }

    fn mark_caster(&mut self, object: u32) {
        if object != crate::gpu_cull::NO_OBJECT {
            self.casters.mark(object as usize);
        }
    }

    /// The face of record `id`, the objects it was and is drawn with marked
    /// for the kept projector maps.
    fn put_face(&mut self, id: usize, face: CullFace) {
        let face = self.animated(id, face);
        let was = self.faces.get(id).copied().unwrap_or(CullFace::NONE);
        if was != face {
            self.mark_caster(was.object);
            self.mark_caster(face.object);
        }
        self.faces.set(id, face);
    }

    /// Follows the objects whose cast shadow can have changed, for
    /// `take_casters`: whether it already did.
    pub(crate) fn watch_casters(&mut self) -> bool {
        self.casters.watch()
    }

    /// Adds to `into` the objects whose faces or records changed since the
    /// last call in a way that can change their shadow.
    pub(crate) fn take_casters(&mut self, into: &mut Vec<u32>) {
        self.casters.take(into);
    }

    /// Record `id`'s shadow goes through texture `through` from now on.
    fn casts_through(&mut self, id: usize, through: Option<u32>) {
        let new = through.unwrap_or(NO_CAST_TEXTURE);
        let old = std::mem::replace(&mut self.cast_texture[id], new);
        if old == new {
            return;
        }
        if let Some(users) = self.cast_textures.get_mut(&old) {
            users.0 -= 1;
            if users.0 == 0 {
                self.cast_textures.remove(&old);
            }
        }
        if new != NO_CAST_TEXTURE {
            self.cast_textures.entry(new).or_insert((0, 0)).0 += 1;
        }
    }

    /// Counts as changed casters (`take_casters`) the objects whose shadow
    /// goes through a texture whose texels were written since the last call:
    /// finer levels that arrived, or a texture made smaller to free memory,
    /// move the edge of a masked caster's shadow with no change of a record.
    /// `revision`: `TextureTable::revision_of`. A texture first seen counts
    /// as written: its record is new, or was just set.
    pub(crate) fn mark_retextured(&mut self, revision: impl Fn(u32) -> Option<u64>) {
        let mut written = std::mem::take(&mut self.retextured);
        written.clear();
        // (in the order of the textures, as the search below needs it)
        for (&texture, (_, seen)) in &mut self.cast_textures {
            let now = revision(texture).unwrap_or(0);
            if now != *seen {
                *seen = now;
                written.push(texture);
            }
        }
        if !written.is_empty() {
            for id in 0..self.cast_texture.len() {
                let through = self.cast_texture[id];
                if through != NO_CAST_TEXTURE && written.binary_search(&through).is_ok() {
                    let object = self.faces.get(id).map_or(crate::gpu_cull::NO_OBJECT, |face| face.object);
                    self.mark_caster(object);
                }
            }
        }
        self.retextured = written;
    }

    /// Follows the records and the faces that change, for `take_changed`:
    /// whether it already did.
    pub(crate) fn watch_changes(&mut self) -> bool {
        self.touched.watch() & self.faces.watch(|a, b| a != b)
    }

    /// Stops following them (`watch_changes`).
    pub(crate) fn unwatch_changes(&mut self) {
        self.touched.unwatch();
        self.faces.unwatch();
    }

    /// Adds to `into` the records that changed since the last call, or
    /// whose face did (one that did both is there twice).
    pub(crate) fn take_changed(&mut self, into: &mut Vec<u32>) {
        self.touched.take(into);
        self.faces.take_touched(into);
    }

    pub fn set(&mut self, id: u32, mut rec: DrawRecord) {
        if let Some(slot) = self.mirror.get_mut(id as usize) {
            if slot.flags[1..3] != rec.flags[1..3] || rec.flags[0] & crate::types::flags::SKINNED == 0 {
                self.skin_products.detach(slot);
            }
            rec.identity[2] = (slot.identity[2] & !DrawRecord::MARKS) | (rec.identity[2] & DrawRecord::MARKS);
            self.coverage[id as usize] = RiggedCoverage::of(&rec);
            let alike = casts_alike(slot, &rec);
            self.blend_material[id as usize] = (BlendMaterial::of(&rec), rec.tex[0]);
            let through = cast_texture(&rec);
            *slot = rec;
            self.casts_through(id as usize, through);
            self.mark_as(id as usize, !alike);
        }
    }

    /// GPU-clock effects keep a static material until placement/theme changes.
    pub fn set_if_changed(&mut self, id: u32, rec: DrawRecord) {
        if let Some(slot) = self.mirror.get(id as usize)
            && bytemuck::bytes_of(slot) != bytemuck::bytes_of(&rec)
        {
            self.set(id, rec);
        }
    }

    /// Place a record: its model matrix, in the world or placed from anchor
    /// matrix `anchor` (`flags::ANCHORED`: what an avatar wears keeps the
    /// same record while its wearer moves). Only what differs is written
    /// (no copy of the whole record), and an unchanged record is not
    /// uploaded again.
    pub fn set_placement(&mut self, id: u32, model: [[f32; 4]; 4], anchor: Option<u32>) {
        if let Some(slot) = self.mirror.get_mut(id as usize) {
            let old_flags = slot.flags;
            slot.set_hud_zoom(1.0);
            slot.set_anchor(anchor);
            if slot.flags != old_flags {
                self.blend_material[id as usize].0 = BlendMaterial::of(slot);
            }
            if slot.model != model || slot.flags != old_flags {
                slot.model = model;
                self.mark(id as usize);
            }
        }
    }

    pub fn set_hud_model(&mut self, id: u32, model: [[f32; 4]; 4], zoom: f32) {
        if let Some(slot) = self.mirror.get_mut(id as usize) {
            let old_flags = slot.flags[0];
            slot.set_hud_zoom(zoom);
            if slot.model != model || slot.flags[0] != old_flags {
                slot.model = model;
                self.mark(id as usize);
            }
        }
    }

    /// The rez effect of a record (`DrawRecord::rez`), uploaded only when
    /// it changes.
    pub fn set_rez(&mut self, id: u32, rez: [u32; 4]) {
        if let Some(slot) = self.mirror.get_mut(id as usize)
            && slot.rez != rez
        {
            slot.rez = rez;
            self.blend_material[id as usize].0 = BlendMaterial::of(slot);
            // (the shadow passes do not read it)
            self.mark_as(id as usize, false);
        }
    }

    /// A record's part in a change of its object's level of detail
    /// (`DrawRecord::lod_fade`), uploaded only when it changes.
    pub fn set_lod_fade(&mut self, id: u32, value: u32) {
        if let Some(slot) = self.mirror.get_mut(id as usize)
            && slot.identity[3] != value
        {
            slot.identity[3] = value;
            self.mark(id as usize);
        }
    }

    /// Bodies and world attachments share one finite portal opening.
    pub fn set_portal_clip(&mut self, id: u32, clip: Option<crate::PortalClip>) {
        if let Some(slot) = self.mirror.get_mut(id as usize) {
            let flags =
                (slot.flags[0] & !crate::types::flags::PORTAL_CLIP) | if clip.is_some() { crate::types::flags::PORTAL_CLIP } else { 0 };
            let data = clip.map_or([0.0; 4], |clip| clip.data);
            if slot.portal_clip != data || slot.flags[0] != flags {
                slot.portal_clip = data;
                slot.flags[0] = flags;
                self.blend_material[id as usize].0 = BlendMaterial::of(slot);
                self.mark(id as usize);
            }
        }
    }

    /// The face drawn with record `id` (GPU draw lists).
    pub fn set_face(&mut self, id: u32, face: CullFace) {
        if (id as usize) < self.mirror.len() {
            self.put_face(id as usize, face);
        }
    }

    pub fn get(&self, id: u32) -> Option<&DrawRecord> {
        self.mirror.get(id as usize)
    }

    pub(crate) fn blend_material(&self, id: u32) -> (BlendMaterial, u32) {
        self.blend_material.get(id as usize).copied().unwrap_or((BlendMaterial::Full, 0))
    }

    pub(crate) fn rigged_coverage(&self, id: u32) -> RiggedCoverage {
        self.coverage.get(id as usize).copied().unwrap_or(RiggedCoverage::Opaque)
    }

    // The texture callback can edit a record after its flush. Only use
    // blend shortcuts when the journal has that version of the record.
    pub(crate) fn packet_material(&self, id: u32) -> (BlendMaterial, u32) {
        if self.dirty.may_be_dirty(id as usize) {
            return (BlendMaterial::Full, 0);
        }
        self.blend_material(id)
    }

    pub(crate) fn packet_coverage(&self, id: u32) -> RiggedCoverage {
        if self.dirty.may_be_dirty(id as usize) {
            return RiggedCoverage::Opaque;
        }
        self.rigged_coverage(id)
    }

    pub fn free(&mut self, id: u32) {
        if let Some(slot) = self.mirror.get_mut(id as usize) {
            self.skin_products.detach(slot);
            self.coverage[id as usize] = RiggedCoverage::Opaque;
            self.blend_material[id as usize] = (BlendMaterial::Full, 0);
            self.casts_through(id as usize, None);
            self.live = self.live.saturating_sub(1);
            self.free.push(id);
            self.put_face(id as usize, CullFace::NONE);
        }
    }

    /// Record the upload of the changed records in the frame's journal;
    /// reallocates the buffer when it is too small.
    pub fn flush(&mut self, device: &wgpu::Device, writes: &mut GpuWrites) {
        self.flush_frame(device, writes, crate::skin_products::Budget::Grow);
    }

    /// A frame with missing palettes, binds or culling data should retry
    /// those allocations before spending any further memory on products.
    pub(crate) fn flush_frame(&mut self, device: &wgpu::Device, writes: &mut GpuWrites, budget: crate::skin_products::Budget) {
        self.faces.flush(device, writes);
        self.grown = 0;
        let rec_size = std::mem::size_of::<DrawRecord>();
        self.uploaded = 0;
        let needed = self.mirror.len() * rec_size;
        let now = Instant::now();
        if needed as u64 > self.buffer.size() && self.backoff.ready(now) {
            let old_size = self.buffer.size();
            // The records the old buffer holds move on the GPU: a submit
            // recorded at this point of the frame's journal, so that the
            // writes of the frames before it are in the old buffer when it
            // is copied, and this frame's writes (recorded below) land
            // after the copy; the new records are all dirty. Writing the
            // whole mirror again through the queue copied 8 to 32 MB on
            // the main thread each time a region outgrew the buffer.
            // (the previous models grow with them, or neither does)
            match self.grown_buffers(device) {
                Ok((grown, prev)) => {
                    self.backoff.succeeded();
                    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("grow draw records"),
                    });
                    enc.copy_buffer_to_buffer(&self.buffer, 0, &grown, 0, old_size);
                    enc.copy_buffer_to_buffer(&self.prev_models, 0, &prev, 0, self.prev_models.size());
                    writes.submit(vec![enc]);
                    self.grown += grown.size() + prev.size();
                    self.buffer = grown;
                    self.prev_models = prev;
                    self.generation += 1;
                }
                Err(e) => {
                    if !self.backoff.waiting() {
                        log::warn!(
                            "draw records not grown to fit {} MB ({e}): the records past {} are not drawn until they fit",
                            needed >> 20,
                            old_size as usize / rec_size
                        );
                    }
                    self.backoff.failed(now);
                }
            }
        }
        // Required records and culling data have first claim on VRAM.
        // A mesh can still be drawn without a new product range.
        let direct = budget == crate::skin_products::Budget::Direct;
        if self.skin_products.direct != direct {
            self.skin_products.direct = direct;
            self.generation += 1;
        }
        let can_grow =
            budget == crate::skin_products::Budget::Grow && needed as u64 <= self.buffer.size() && self.faces.gpu_len() == self.faces.len();
        let grown = self.skin_products.flush(device, writes, can_grow);
        if grown != 0 {
            self.grown += grown;
            self.generation += 1;
        }
        self.seed_fresh(writes);
        if !self.dirty.any() {
            return;
        }
        // (records past the buffer wait for its growth, which copies the
        // old ones and keeps the rest dirty)
        let fits = self.buffer.size() as usize / rec_size;
        let mut waiting = Vec::new();
        for range in self.dirty.take_ranges(self.mirror.len()) {
            if range.end > fits {
                waiting.push(range.start.max(fits)..range.end);
            }
            let range = range.start.min(fits)..range.end.min(fits);
            for (first, records) in self.mirror.runs(range.start, range.end) {
                writes.write_buffer(&self.buffer, (first * rec_size) as u64, bytemuck::cast_slice(records));
                self.uploaded += std::mem::size_of_val(records) as u64;
            }
        }
        for r in waiting {
            for k in r {
                self.dirty.mark(k);
            }
        }
    }

    /// The previous model of the records handed out since the last flush:
    /// their model as it is now (placed since `alloc` included), neighbouring
    /// ids in one write. Those past the buffer wait for its growth.
    fn seed_fresh(&mut self, writes: &mut GpuWrites) {
        if self.fresh.is_empty() {
            return;
        }
        let fits = self.prev_models.size() as usize / 64;
        let ids = &mut self.fresh;
        ids.sort_unstable();
        ids.dedup();
        let mut i = 0;
        while i < ids.len() {
            let first = ids[i];
            if first as usize >= fits {
                break;
            }
            let mut next = first;
            while i < ids.len() && ids[i] == next && (next as usize) < fits {
                next += 1;
                i += 1;
            }
            let models = (first..next).map(|id| self.mirror.get(id as usize).map_or([[0.0; 4]; 4], |r| r.model));
            writes.write_buffer_values(&self.prev_models, first as u64 * 64, models);
        }
        // Keep the unwritten suffix on allocation failure and reuse the
        // capacity for arrivals on the next frame.
        ids.drain(..i);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_casts_alike_until_what_its_shadow_reads_changes() {
        let rec = DrawRecord {
            base_color: [0.5, 0.5, 0.5, 0.8],
            tex: [3, 4, 5, 6],
            ..Default::default()
        };
        // its colour, its glow, its shine and its other maps: the same shadow
        let mut lit = rec;
        lit.base_color = [1.0, 0.0, 0.0, 0.8];
        lit.emissive = [4.0; 4];
        lit.spec_color = [0.2; 4];
        lit.tex = [3, 9, 9, 9];
        lit.rez = [1, 2, 3, 4];
        assert!(casts_alike(&rec, &lit));
        let changes: [fn(&mut DrawRecord); 8] = [
            |r| r.model[3][0] = 1.0,
            |r| r.base_color[3] = 0.2,
            |r| r.tex[0] = 8,
            |r| r.uv_st[0] = 2.0,
            |r| r.params[3] = 0.7,
            |r| r.flags[0] |= crate::types::flags::ALPHA_MASK,
            |r| r.anim[0] = 1,
            |r| r.identity[3] = 5,
        ];
        for change in changes {
            let mut other = rec;
            change(&mut other);
            assert!(!casts_alike(&rec, &other));
        }
    }

    /// GPU: `cargo test --workspace the_store_tells_the_casters -- --ignored`.
    #[test]
    #[ignore]
    fn the_store_tells_the_casters_whose_texture_was_written() {
        use crate::gpu_cull::pass;
        use crate::types::flags::{ALPHA_BLEND, ALPHA_MASK};
        let _gpu = crate::test_gpu::lock();
        let Some((device, _)) = crate::test_gpu::device() else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let mut store = RecordStore::new(&device);
        store.watch_casters();
        let record = |texture: u32, flags: u32| DrawRecord {
            tex: [texture, 0, 0, 0],
            flags: [flags, 0, 0, 0],
            ..Default::default()
        };
        let face = |object: u32, bits: u32| CullFace {
            index_count: 3,
            object,
            bits,
            ..CullFace::NONE
        };
        // an opaque wall and a fence on texture 5, leaves on 6, glass on 7
        let wall = store.alloc(record(5, 0));
        let fence = store.alloc(record(5, ALPHA_MASK));
        let leaves = store.alloc(record(6, ALPHA_MASK));
        let glass = store.alloc(record(7, ALPHA_BLEND));
        for (id, object, bits) in [
            (wall, 1, pass::OPAQUE),
            (fence, 2, pass::MASK),
            (leaves, 3, pass::MASK),
            (glass, 4, pass::BLEND),
        ] {
            store.set_face(id, face(object, bits));
        }
        let mut revisions = std::collections::HashMap::from([(5u32, 10u64), (6, 10), (7, 10)]);
        let told = |store: &mut RecordStore, revisions: &std::collections::HashMap<u32, u64>| {
            // (what the faces and the records told is not what is asked here)
            store.take_casters(&mut Vec::new());
            store.mark_retextured(|texture| revisions.get(&texture).copied());
            let mut ids = Vec::new();
            store.take_casters(&mut ids);
            ids.sort_unstable();
            ids
        };
        // textures first seen: every caster whose shadow goes through one
        assert_eq!(told(&mut store, &revisions), [2, 3, 4]);
        assert!(told(&mut store, &revisions).is_empty());
        // texture 5 written: the fence, not the wall that never samples it
        revisions.insert(5, 11);
        assert_eq!(told(&mut store, &revisions), [2]);
        assert!(told(&mut store, &revisions).is_empty());
        // the fence made opaque, the wall masked: the texture is the wall's
        store.set(fence, record(5, 0));
        store.set(wall, record(5, ALPHA_MASK));
        revisions.insert(5, 12);
        assert_eq!(told(&mut store, &revisions), [1]);
        // the leaves take the glass's texture: it is first seen for neither
        store.set(leaves, record(7, ALPHA_MASK));
        assert!(told(&mut store, &revisions).is_empty());
        revisions.insert(7, 11);
        assert_eq!(told(&mut store, &revisions), [3, 4]);
        // a freed record is told no more, nor the one that takes its slot
        // while it is opaque; a texture nobody casts through is forgotten
        store.free(glass);
        let again = store.alloc(record(7, 0));
        assert_eq!(again, glass);
        store.set_face(again, face(5, pass::OPAQUE));
        store.free(leaves);
        assert!(store.cast_textures.keys().eq([5u32].iter()));
        revisions.insert(7, 12);
        assert!(told(&mut store, &revisions).is_empty());
        // a texture whose slot was freed reads as written once
        revisions.remove(&5);
        assert_eq!(told(&mut store, &revisions), [1]);
        assert!(told(&mut store, &revisions).is_empty());
    }

    /// GPU: `cargo test --workspace the_store_tells_the_casters -- --ignored`.
    #[test]
    #[ignore]
    fn the_store_tells_the_casters_whose_shadow_changed() {
        use crate::gpu_cull::{FACE_ANIMATED, pass};
        let _gpu = crate::test_gpu::lock();
        let Some((device, _)) = crate::test_gpu::device() else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let mut store = RecordStore::new(&device);
        assert!(!store.watch_casters());
        let face = |object: u32, bits: u32| CullFace {
            index_count: 3,
            object,
            bits,
            ..CullFace::NONE
        };
        let taken = |store: &mut RecordStore| {
            let mut ids = Vec::new();
            store.take_casters(&mut ids);
            ids.sort_unstable();
            ids
        };
        let a = store.alloc(DrawRecord::default());
        let b = store.alloc(DrawRecord::default());
        store.set_face(a, face(7, pass::OPAQUE));
        store.set_face(b, face(9, pass::MASK));
        assert_eq!(taken(&mut store), [7, 9]);
        // the same face again, a colour, the rez effect: no shadow changed
        store.set_face(a, face(7, pass::OPAQUE));
        let mut red = *store.get(a).expect("record");
        red.base_color = [1.0, 0.0, 0.0, 1.0];
        store.set(a, red);
        store.set_rez(a, [1, 2, 3, 4]);
        assert!(taken(&mut store).is_empty());
        // moved, handed to another object, freed
        store.set_placement(a, glam::Mat4::from_translation(glam::Vec3::X).to_cols_array_2d(), None);
        assert_eq!(taken(&mut store), [7]);
        store.set_face(a, face(8, pass::OPAQUE));
        assert_eq!(taken(&mut store), [7, 8]);
        store.free(a);
        assert_eq!(taken(&mut store), [8]);
        // a masked face whose texture animation starts, then stops
        let mut animated = *store.get(b).expect("record");
        animated.flags[0] |= crate::types::flags::TEX_ANIM | crate::types::flags::ALPHA_MASK;
        store.set(b, animated);
        assert_eq!(store.faces.get(b as usize).map(|f| f.bits & FACE_ANIMATED), Some(FACE_ANIMATED));
        assert_eq!(taken(&mut store), [9]);
        store.set_face(b, face(9, pass::MASK));
        assert_eq!(store.faces.get(b as usize).map(|f| f.bits & FACE_ANIMATED), Some(FACE_ANIMATED));
        animated.flags[0] &= !crate::types::flags::TEX_ANIM;
        store.set(b, animated);
        assert_eq!(store.faces.get(b as usize).map(|f| f.bits & FACE_ANIMATED), Some(0));
        // an opaque one: its shadow is its shape
        let mut opaque = DrawRecord::default();
        opaque.flags[0] = crate::types::flags::TEX_ANIM;
        let c = store.alloc(opaque);
        store.set_face(c, face(3, pass::OPAQUE));
        assert_eq!(store.faces.get(c as usize).map(|f| f.bits & FACE_ANIMATED), Some(0));
    }

    #[test]
    fn blocks_grow_without_moving_and_give_contiguous_runs() {
        let mut b = Blocks::new();
        for i in 0..(2 * BLOCK + 10) as u32 {
            b.push(i);
        }
        assert_eq!(b.len(), 2 * BLOCK + 10);
        assert_eq!(b.blocks.len(), 3);
        let first = b.get(0).map(|v| v as *const u32);
        for i in 0..BLOCK as u32 {
            b.push(i);
        }
        // nothing moved
        assert_eq!(b.get(0).map(|v| v as *const u32), first);
        assert_eq!(b.get(BLOCK + 3), Some(&(BLOCK as u32 + 3)));
        assert_eq!(b.get(b.len()), None);
        if let Some(v) = b.get_mut(2 * BLOCK) {
            *v = 7;
        }
        assert_eq!(b.get(2 * BLOCK), Some(&7));
        // a range inside a block: one run
        let runs: Vec<(usize, usize)> = b.runs(10, 20).map(|(at, s)| (at, s.len())).collect();
        assert_eq!(runs, [(10, 10)]);
        // across blocks: cut at the block borders, clamped to the length
        let runs: Vec<(usize, usize)> = b.runs(BLOCK - 64, b.len() + 500).map(|(at, s)| (at, s.len())).collect();
        assert_eq!(runs, [(BLOCK - 64, 64), (BLOCK, BLOCK), (2 * BLOCK, BLOCK), (3 * BLOCK, 10)]);
        let (at, s) = b.runs(BLOCK - 1, BLOCK + 1).nth(1).expect("second run");
        assert_eq!((at, s), (BLOCK, &[BLOCK as u32][..]));
        assert!(b.runs(5, 5).next().is_none());
        assert!(b.runs(b.len(), b.len() + 1).next().is_none());
    }

    #[test]
    fn dirty_chunks_fit_in_blocks() {
        assert!(BLOCK.is_multiple_of(crate::gpu_cull::CHUNK));
    }

    #[test]
    fn only_a_missing_span_needs_replacing_and_never_just_the_difference() {
        let room = MeshSpace::from_faces([(10, 9), (3, 5)]);
        let need = |v, i| room.missing(MeshSpace::from_faces([(v, i)]));
        assert_eq!(need(10, 10), None);
        assert_eq!(need(0, 100), None);
        assert_eq!(
            need(11, 3),
            Some(MeshSpace {
                vertices: 11,
                vertex_span: 11,
                ..Default::default()
            })
        );
        assert_eq!(
            need(1, 11),
            Some(MeshSpace {
                indices: 12,
                index_span: 12,
                ..Default::default()
            })
        );
        let both = need(11, 11).unwrap();
        assert_eq!(both, MeshSpace::from_faces([(11, 11)]));
        assert!(!{
            let mut spans = room;
            spans.admit(both)
        });
        assert!(MeshSpace::from_faces([(11, 1), (2, 11)]).admit(both));
        assert_eq!(room.bytes(), 13 * (VERTEX_SIZE + SKIN_SIZE) + 32);
    }

    #[test]
    fn retry_room_counts_fragmentation_and_each_faces_index_padding() {
        let mut vertices = RangeAllocator::new(23);
        let mut indices = RangeAllocator::new(24);
        vertices.alloc(23).unwrap();
        indices.alloc(24).unwrap();
        vertices.free(0, 9);
        vertices.free(12, 9);
        indices.free(0, 8);
        indices.free(12, 8);
        let mut room = MeshSpace::available(&vertices, &indices);
        let initial = room;
        // Large enough in total but no single hole can hold the face.
        assert!(!room.admit(MeshSpace::from_faces([(10, 3)])));
        assert!(!room.admit(MeshSpace::from_faces([(5, 9)])));
        // Five triangles in five faces need twenty indices, not sixteen.
        assert!(!room.admit(MeshSpace::from_faces([(3, 3); 5])));
        assert_eq!(room, initial);
        assert!(room.admit(MeshSpace::from_faces([(0, 9), (12, 0), (9, 6), (9, 3)])));
        assert!(!room.admit(MeshSpace::from_faces([(1, 3)])));
        assert_eq!((room.vertices, room.indices), (0, 6));
    }

    #[test]
    fn a_reserved_vertex_tail_only_skips_growth_if_the_new_face_fits() {
        let mut ranges = RangeAllocator::new(100);
        ranges.alloc(90).unwrap();
        let initial = vec![140, 120, 105];
        let mut growth = Growth {
            sizes: initial.clone(),
            defer_exact: false,
        };
        growth.reuse_vertices(&ranges, 110, 21);
        assert_eq!(growth.sizes, initial);
        growth.reuse_vertices(&ranges, 110, 20);
        assert_eq!(growth.sizes, [110, 105]);
        ranges.alloc(10).unwrap();
        ranges.free(0, 20);
        assert_eq!(ranges.free_tail(), 0);
        let mut more = Growth {
            sizes: initial.clone(),
            defer_exact: false,
        };
        more.reuse_vertices(&ranges, 110, 21);
        assert_eq!(more.sizes, initial);
        more.reuse_vertices(&ranges, 140, 21);
        assert_eq!(more.sizes, initial);
    }

    /// Refuse only the second allocation of a pair. Exercise uploads to
    /// both sides of the split and compare the final bytes after both
    /// frames have run, without depending on the machine's free VRAM.
    #[test]
    #[ignore = "requires a Vulkan device"]
    fn split_vertex_growth_keeps_the_shared_prefix_and_both_upload_paths() {
        let _gpu = crate::test_gpu::lock();
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::VULKAN;
        let instance = wgpu::Instance::new(desc);
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("Vulkan adapter");
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("GPU device");
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut arena = GeometryArena::new(&device, device.limits().max_buffer_size);
        let mut uploads = UploadQueue::new(&device, true);
        let mut writes = GpuWrites::default();
        let submit = |uploads: &mut UploadQueue, writes: &mut GpuWrites| {
            writes.replay(&mut crate::writes::QueueSink(&queue));
            let mut frame = uploads.take_frame();
            queue.submit(frame.take_commands());
            frame.after_submit(&queue);
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        };
        let v = [Vertex::new([2., 3., 5.], [0., 0., 1.], [0.2, 0.7]); 6];
        let skin = [SkinVertex {
            joints: [7, 3, 2, 1],
            weights: [20000, 21000, 23000, 1535],
        }; 6];
        let indices = [0, 1, 2];
        let (old, _) = arena.capacity();
        let cap = old + 2048;
        let first = arena
            .alloc(&device, &mut writes, &mut uploads, &v[..3], Some(&skin[..3]), &indices)
            .unwrap();
        assert_eq!(first.vertex_offset, 0);
        let original_skin = arena.skin_buffer.clone();
        let refuse = |label: &'static str, size| {
            if label == "skin arena" {
                return Err(String::from("no room for both"));
            }
            GeometryArena::try_make(&device, label, size, wgpu::BufferUsages::VERTEX)
        };
        assert!(
            arena
                .replace_streams(&device, &mut writes, &mut uploads, cap, false, refuse)
                .is_err()
        );
        assert_eq!(arena.take_grown(), 0);
        assert!(
            arena
                .replace_streams(&device, &mut writes, &mut uploads, cap, true, refuse)
                .is_err()
        );
        assert_eq!(arena.take_grown(), u64::from(cap) * VERTEX_SIZE);
        assert_eq!(arena.capacity().0, old);
        assert_eq!(arena.skin_buffer, original_skin);
        assert_eq!(arena.vertex_buffer.size(), u64::from(cap) * VERTEX_SIZE);
        assert!(arena.vertices.alloc(old - 2).is_none());
        submit(&mut uploads, &mut writes);
        let staged = StagedMesh::new(uploads.pool(), &v[3..], Some(&skin[3..]), &indices).expect("staging");
        uploads.prepare();
        let second = arena.alloc_staged(&device, &mut writes, &mut uploads, &staged).unwrap();
        assert_eq!(second.vertex_offset, 3);
        let vertex = arena.vertex_buffer.clone();
        arena.set_pressure(2);
        // Fill the rest of the prefix. The next allocation needs new skin.
        assert_eq!(arena.vertices.alloc(old - 6), Some(6));
        let next = arena.reserve(&device, &mut writes, &mut uploads, 3, true, 3).unwrap();
        assert_eq!(next.vertex_offset, old);
        assert_eq!(arena.capacity().0, cap);
        assert_eq!(arena.vertex_buffer, vertex);
        assert_ne!(arena.skin_buffer, original_skin);
        assert_eq!(arena.take_grown(), u64::from(cap) * SKIN_SIZE);
        submit(&mut uploads, &mut writes);
        for (src, expected) in [
            (&arena.vertex_buffer, bytemuck::cast_slice::<_, u8>(&v)),
            (&arena.skin_buffer, bytemuck::cast_slice::<_, u8>(&skin)),
        ] {
            let size = expected.len() as u64;
            let out = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: crate::readback::readback_size(size),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut enc = device.create_command_encoder(&Default::default());
            enc.copy_buffer_to_buffer(src, 0, &out, 0, size);
            queue.submit([enc.finish()]);
            out.map_async(wgpu::MapMode::Read, .., |r| r.expect("map"));
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            assert_eq!(&out.get_mapped_range(..size).unwrap()[..], expected);
        }
        assert!(pollster::block_on(scope.pop()).is_none());
    }

    /// GPU round trip of the geometry arena: meshes written by the main
    /// thread and meshes staged as by a job, across a growth of both
    /// arenas (the copies recorded before it must land first), read back
    /// from the arena buffers. Needs a GPU, so not run by check.ps1:
    /// `cargo test --workspace arena_round_trip -- --ignored`.
    #[test]
    #[ignore]
    fn arena_round_trip_on_the_gpu() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        let mut arena = GeometryArena::new(&device, 1 << 30);
        round_trip(&device, &queue, &mut arena);
        assert!(arena.vertices.capacity() > 2 * 1024 * 1024 && arena.indices.capacity() > 8 * 1024 * 1024);
    }

    /// The same where its memory comes in place, as this card does it and as
    /// one that wants memory everywhere does; with ray tracing where the card
    /// has it. Then everything leaves, the memory with it, and comes again; the
    /// arena goes while a squeeze is on its way.
    /// `cargo test --workspace arena_in_place_round_trip -- --ignored`.
    #[test]
    #[cfg(not(target_os = "macos"))]
    #[ignore]
    fn arena_in_place_round_trip_on_the_gpu() {
        let _gpu = crate::test_gpu::lock();
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::VULKAN;
        let instance = wgpu::Instance::new(desc);
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .expect("Vulkan adapter");
        for (whole, traced) in [(false, false), (false, true), (true, false), (true, true)] {
            let Some(binding) = crate::geometry_memory::Binding::of_this_card(&adapter, whole) else {
                eprintln!("{}: no buffer gets its memory by parts: skipped", adapter.get_info().name);
                return;
            };
            let features = if traced {
                adapter.features() & crate::rt_shadows::FEATURES
            } else {
                wgpu::Features::empty()
            };
            let descriptor = wgpu::DeviceDescriptor {
                required_features: features,
                required_limits: adapter.limits(),
                // SAFETY: a test of the ray tracer's buffers.
                experimental_features: unsafe { wgpu::ExperimentalFeatures::enabled() },
                ..Default::default()
            };
            let plan = crate::gpu_diagnostics::vulkan::Plan {
                geometry: Some(binding),
                ..Default::default()
            };
            let (device, queue) = crate::gpu_diagnostics::vulkan::open(&adapter, &descriptor, &plan).expect("GPU device");
            let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
            let mut arena = GeometryArena::open(&device);
            let first = arena.bytes();
            assert!(arena.in_place.is_some(), "opened for it");
            let fill = |arena: &mut GeometryArena| {
                let buffer = arena.vertex_buffer.clone();
                let meshes = round_trip(&device, &queue, arena);
                assert_eq!(arena.vertex_buffer, buffer, "nothing moves");
                let full = arena.bytes();
                assert!(full > first && full < 2 * arena.used_bytes(), "{full} for {}", arena.used_bytes());
                assert!(crate::geometry_memory::bytes() >= full);
                meshes
            };
            let mut meshes = fill(&mut arena);
            squeezed(&mut meshes, &mut arena);
            meshes.retain(&mut arena, |_| false);
            assert_eq!(arena.used_bytes(), 0);
            // (a block that the last frame asked for opens only now: it leaves
            // a second after the others)
            let until = Instant::now() + Duration::from_secs(8);
            while arena.bytes() > 0 && Instant::now() < until {
                meshes.frame(&mut arena);
                device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
                std::thread::sleep(Duration::from_millis(2));
            }
            assert_eq!(arena.bytes(), 0, "all of it went back");
            // all of it again, and the arena goes in the middle of a squeeze
            arena.set_pressure(0);
            let mut meshes = fill(&mut arena);
            arena.set_pressure(2);
            meshes.retain(&mut arena, |i| i % 4 == 1);
            let until = Instant::now() + Duration::from_secs(4);
            while crate::geometry_memory::passing() == 0 && Instant::now() < until {
                meshes.frame(&mut arena);
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(crate::geometry_memory::passing() > 0, "some of it there twice");
            drop(meshes);
            drop(arena);
            device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            assert_eq!(crate::geometry_memory::bytes(), 0, "nothing stays behind");
            assert_eq!(crate::geometry_memory::passing(), 0);
            assert!(pollster::block_on(scope.pop()).is_none());
        }
    }

    /// Memory is short, and most of the meshes leave, a few at a time while
    /// others come: the arena goes from one set of its buffers to the other
    /// again and again. What stays is the same to the byte, in little more
    /// memory than it takes.
    #[cfg(not(target_os = "macos"))]
    fn squeezed(meshes: &mut Meshes<'_>, arena: &mut GeometryArena) {
        arena.set_pressure(2);
        let full = arena.bytes();
        let (mut seen, mut buffer) = (0, arena.vertex_buffer.clone());
        let mut frames = |meshes: &mut Meshes<'_>, arena: &mut GeometryArena, seconds: f32| {
            let until = Instant::now() + Duration::from_secs_f32(seconds);
            while Instant::now() < until {
                meshes.frame(arena);
                meshes.device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
                if arena.vertex_buffer != buffer {
                    buffer = arena.vertex_buffer.clone();
                    seen += 1;
                    meshes.check(arena);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            seen
        };
        // small ones between the large ones, which then leave
        for i in 100..160u32 {
            meshes.add(arena, i, 700 + 311 * (i % 7), 4_000 + 1_001 * (i % 5));
        }
        meshes.retain(arena, |i| i >= 100 || i % 4 == 1);
        assert!(frames(meshes, arena, 3.0) >= 2, "the frames went over to other buffers");
        meshes.check(arena);
        // one more may be on its way: once it is over, the thread holds what
        // the arena knows of (and the spare block, where the card wants memory
        // everywhere)
        let beside = |arena: &GeometryArena| crate::geometry_memory::bytes().abs_diff(arena.bytes());
        let until = Instant::now() + Duration::from_secs(5);
        while !matches!(beside(arena), 0 | 0x40_0000) && Instant::now() < until {
            frames(meshes, arena, 0.02);
        }
        assert!(
            matches!(beside(arena), 0 | 0x40_0000),
            "{} bytes there twice for good",
            beside(arena)
        );
        assert_eq!(arena.passing_bytes(), 0);
        let (held, used) = (arena.bytes(), arena.used_bytes());
        assert!(
            held < full / 2 && held < used + (30 << 20),
            "{held} bytes for {used}, {full} before"
        );
        // more come where there was no memory any more, while others leave
        for i in 200..260u32 {
            meshes.add(arena, i, 20_000 + 977 * (i % 11), 60_000 + 6_001 * (i % 9));
            meshes.retain(arena, |k| k != i - 100 && k != i - 130);
            frames(meshes, arena, 0.05);
        }
        meshes.check(arena);
        assert!(frames(meshes, arena, 1.6) >= 4);
        meshes.check(arena);
    }

    /// Meshes put in an arena frame after frame, as the viewer does it.
    struct Meshes<'a> {
        device: &'a wgpu::Device,
        queue: &'a wgpu::Queue,
        uploads: UploadQueue,
        writes: GpuWrites,
        /// Each with its number, and whether it fills the second stream.
        live: Vec<(u32, MeshAlloc, bool)>,
    }

    impl<'a> Meshes<'a> {
        fn new(device: &'a wgpu::Device, queue: &'a wgpu::Queue) -> Self {
            Meshes {
                device,
                queue,
                uploads: UploadQueue::new(device, true),
                writes: GpuWrites::default(),
                live: Vec::new(),
            }
        }

        fn content(i: u32, vcount: u32, icount: u32) -> (Vec<Vertex>, Vec<SkinVertex>, Vec<u16>) {
            let v = (0..vcount).map(|k| Vertex::new([i as f32, k as f32, 0.5], [0.0, 0.0, 1.0], [k as f32, i as f32]));
            let skin = |k: u32| SkinVertex {
                joints: [i as u8, k as u8, (i >> 8) as u8, (k >> 8) as u8],
                weights: [u16::MAX, 0, 0, 0],
            };
            let idx = (0..icount).map(|k| ((k + i) % vcount) as u16);
            (v.collect(), (0..vcount).map(skin).collect(), idx.collect())
        }

        /// The mesh of this number, written or staged in turn; after two of
        /// them a frame: the copies are submitted, the chunks come back.
        fn add(&mut self, arena: &mut GeometryArena, i: u32, vcount: u32, icount: u32) {
            let (v, sk, idx) = Self::content(i, vcount, icount);
            let skinned = i.is_multiple_of(3);
            let skin = skinned.then_some(&sk[..]);
            let mesh = if i.is_multiple_of(2) {
                let staged = StagedMesh::new(self.uploads.pool(), &v, skin, &idx).expect("staging room");
                self.uploads.prepare();
                assert!(staged.data.ready());
                arena.alloc_staged(self.device, &mut self.writes, &mut self.uploads, &staged)
            } else {
                arena.alloc(self.device, &mut self.writes, &mut self.uploads, &v, skin, &idx)
            };
            self.live.push((i, mesh.expect("room in the arena"), skinned));
            if !i.is_multiple_of(2) {
                self.frame(arena);
                self.device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            }
        }

        /// A frame as the render thread runs it: the journal in order, the
        /// frame's copies, the way to the geometry's other buffers, then the
        /// staging memory that comes back.
        fn frame(&mut self, arena: &mut GeometryArena) {
            self.writes.replay(&mut crate::writes::QueueSink(self.queue));
            let mut frame = self.uploads.take_frame();
            arena.end_frame(&mut frame);
            self.queue.submit(frame.take_commands());
            if let Some(go_over) = frame.go_over.take() {
                go_over.submit(self.device, self.queue, |copies| {
                    self.queue.submit(copies);
                });
            }
            frame.after_submit(self.queue);
        }

        fn read(&self, buffer: &wgpu::Buffer, offset: u64, size: u64) -> Vec<u8> {
            let out = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: crate::readback::readback_size(size),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut enc = self.device.create_command_encoder(&Default::default());
            enc.copy_buffer_to_buffer(buffer, offset, &out, 0, size);
            self.queue.submit([enc.finish()]);
            out.map_async(wgpu::MapMode::Read, .., |r| r.expect("map"));
            self.device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            out.get_mapped_range(..size).expect("mapped payload").to_vec()
        }

        /// The arena has each of them, to the byte.
        fn check(&self, arena: &GeometryArena) {
            for &(i, m, skinned) in &self.live {
                let (v, sk, idx) = Self::content(i, m.vertex_count, m.index_count);
                let (at, len) = (u64::from(m.vertex_offset), u64::from(m.vertex_count));
                let got = self.read(&arena.vertex_buffer, at * VERTEX_SIZE, len * VERTEX_SIZE);
                assert!(got == bytemuck::cast_slice::<_, u8>(&v), "mesh {i} vertices");
                if skinned {
                    let got = self.read(&arena.skin_buffer, at * SKIN_SIZE, len * SKIN_SIZE);
                    assert!(got == bytemuck::cast_slice::<_, u8>(&sk), "mesh {i} skin");
                }
                // the padded allocation: an odd count repeats its last index
                let got = self.read(
                    &arena.index_buffer,
                    u64::from(m.index_offset) * 2,
                    u64::from(m.index_alloc_len()) * 2,
                );
                let mut padded = idx.clone();
                padded.resize(m.index_alloc_len() as usize, idx[idx.len() - 1]);
                assert!(got == bytemuck::cast_slice::<_, u8>(&padded), "mesh {i} indices");
            }
        }

        /// Frees those that `keep` refuses.
        fn retain(&mut self, arena: &mut GeometryArena, keep: impl Fn(u32) -> bool) {
            let gone = |&mut (i, ..): &mut (u32, MeshAlloc, bool)| !keep(i);
            for (_, mesh, _) in self.live.extract_if(.., gone) {
                arena.free(mesh);
            }
        }
    }

    /// Eighty meshes, enough vertices and indices to outgrow both of the first
    /// buffers (2 M / 8 M), then read back.
    fn round_trip<'a>(device: &'a wgpu::Device, queue: &'a wgpu::Queue, arena: &mut GeometryArena) -> Meshes<'a> {
        let mut meshes = Meshes::new(device, queue);
        for i in 0..80u32 {
            meshes.add(arena, i, 60_000, 300_001 + (i % 2));
        }
        meshes.frame(arena);
        meshes.check(arena);
        meshes
    }

    /// The budget must cover the rounded allocation and the old buffers
    /// retained by the copy journal, not just the requested element count.
    #[test]
    #[ignore]
    fn geometry_growth_ahead_budgets_the_actual_rounded_buffers() {
        let _gpu = crate::test_gpu::lock();
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::VULKAN;
        let instance = wgpu::Instance::new(desc);
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("Vulkan adapter");
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("GPU device");
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut arena = GeometryArena::new(&device, device.limits().max_buffer_size);
        let mut writes = GpuWrites::default();
        let mut uploads = UploadQueue::new(&device, false);
        let (old_vertices, old_indices) = arena.capacity();
        let wish = old_vertices + 1;
        let allowance = wish as u64 * (VERTEX_SIZE + SKIN_SIZE);
        let old = arena.vertex_buffer.clone();
        assert!(!arena.grow_ahead(&device, &mut writes, &mut uploads, wish, old_indices, Some(allowance)));
        assert_eq!(arena.vertex_buffer, old, "the rounded wish cannot fit this allowance");
        let allowance = 80 << 20;
        assert!(arena.grow_ahead(&device, &mut writes, &mut uploads, wish, old_indices, Some(allowance)));
        let (vertices, indices) = arena.capacity();
        assert!(vertices > old_vertices && vertices < (3 << 20));
        assert_eq!(indices, old_indices);
        assert!(arena.vertex_buffer.size() + arena.skin_buffer.size() <= allowance);
        // Replay while the journal still owns the previous buffers: both
        // generations coexist until the copy is submitted and completed.
        writes.replay(&mut crate::writes::QueueSink(&queue));
        queue.submit([]);
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        assert!(pollster::block_on(scope.pop()).is_none());
    }

    #[test]
    #[ignore = "Run on Vulkan in a separate process with AURORA_GPU_OOM=64"]
    fn modest_arena_falls_back_then_reuses_space_during_backoff() {
        assert_eq!(std::env::var("AURORA_GPU_OOM").as_deref(), Ok("64"));
        let _gpu = crate::test_gpu::lock();
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::VULKAN;
        let instance = wgpu::Instance::new(desc);
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("Vulkan adapter");
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("GPU device");
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut arena = GeometryArena::new(&device, device.limits().max_buffer_size);
        let mut writes = GpuWrites::default();
        let mut uploads = UploadQueue::new(&device, false);
        arena.set_pressure(1);
        let (v, i) = arena.capacity();
        arena.set_loading_region(Some(1));
        // A refused reservation rules out more speculation (even a
        // smaller one), but must not block a real mesh.
        assert!(!arena.grow_ahead(&device, &mut writes, &mut uploads, v + 1, i, None));
        arena.set_loading_region(Some(1));
        assert!(!arena.grow_ahead(&device, &mut writes, &mut uploads, v, i + 2, None));
        arena.set_loading_region(Some(2));
        assert!(!arena.ahead_refused);
        assert!(!arena.grow_ahead(&device, &mut writes, &mut uploads, v + 1, i, None));
        assert!(arena.ahead_refused);
        arena.set_loading_region(None);
        arena.set_loading_region(Some(2));
        assert!(!arena.ahead_refused);
        assert_eq!(arena.capacity(), (v, i));
        let first = arena.reserve(&device, &mut writes, &mut uploads, v, true, 3).unwrap();
        // Both the doubling and the intermediate buffer exceed 64 MiB.
        // The last try fits, and the original data stays at its offset.
        let second = arena.reserve(&device, &mut writes, &mut uploads, 60_000, true, 3).unwrap();
        assert_eq!(second.vertex_offset, v);
        assert_eq!(second.index_offset, 4);
        assert_eq!(arena.capacity(), (v + 60_000, i));
        arena.set_pressure(2);
        let current = arena.vertex_buffer.clone();
        let before = Instant::now();
        assert!(arena.reserve(&device, &mut writes, &mut uploads, 1 << 20, true, 3).is_none());
        assert!(!arena.backoff.ready(before));
        assert_eq!(arena.vertex_buffer, current);
        let need = MeshSpace::from_faces([(1 << 20, 3)]);
        assert!(!arena.retry_room(before).unwrap().admit(need));
        assert!(arena.missing_for_face(1 << 20, 3).is_some());
        assert!(arena.retry_room(before + Duration::from_secs(31)).is_none());
        arena.free(first);
        assert!(arena.missing_for_face(1 << 20, 3).is_none());
        assert!(arena.missing_for_face(1 << 20, i + 1).is_some());
        assert!(arena.retry_room(before).unwrap().admit(need));
        let recycled = arena.reserve(&device, &mut writes, &mut uploads, 1 << 20, true, 3).unwrap();
        assert_eq!(recycled.vertex_offset, 0);
        assert_eq!(recycled.index_offset, 0);
        arena.set_pressure(1);
        assert!(!arena.grow_ahead(&device, &mut writes, &mut uploads, v, i + 2, None));
        arena.backoff.failed(before - Duration::from_secs(31));
        assert!(arena.grow_ahead(&device, &mut writes, &mut uploads, v, i + 2, None));
        writes.replay(&mut crate::writes::QueueSink(&queue));
        queue.submit([]);
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        assert!(pollster::block_on(scope.pop()).is_none());
    }

    #[test]
    #[ignore = "Run on Vulkan in a separate process with AURORA_GPU_OOM=81"]
    fn pressured_arena_defers_tiny_copies_and_rearms_after_recovery() {
        assert_eq!(std::env::var("AURORA_GPU_OOM").as_deref(), Ok("81"));
        let _gpu = crate::test_gpu::lock();
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::VULKAN;
        let instance = wgpu::Instance::new(desc);
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("Vulkan adapter");
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("GPU device");
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut arena = GeometryArena::new(&device, device.limits().max_buffer_size);
        let mut writes = GpuWrites::default();
        let mut uploads = UploadQueue::new(&device, false);
        arena.set_pressure(2);
        // Fill an 80 MiB index buffer. There is room for the eight
        // extra bytes a padded triangle asks for, but not for 1/32 more.
        let count = 40 << 20;
        let first = arena.reserve(&device, &mut writes, &mut uploads, 3, true, count).unwrap();
        assert_eq!(arena.take_grown(), 80 << 20);
        assert!(!arena.retryable);
        arena.set_retryable(true);
        assert!(arena.reserve(&device, &mut writes, &mut uploads, 3, true, 3).is_none());
        assert_eq!(arena.take_grown(), 0);
        assert_eq!(arena.used(), (3, u64::from(count)));
        assert!(!arena.backoff.waiting());
        let deadline = arena.index_delay.exact_after.unwrap();
        assert!(arena.vertex_delay.exact_after.is_none());
        assert!(arena.reserve(&device, &mut writes, &mut uploads, 3, true, 3).is_none());
        assert_eq!(arena.index_delay.exact_after, Some(deadline));
        arena.free(first);
        assert_eq!(arena.reserve(&device, &mut writes, &mut uploads, 3, true, count), Some(first));
        // A prim needs the same eight bytes immediately. No timeout or
        // global backoff reset should be needed to make it appear.
        arena.set_retryable(false);
        let second = arena.reserve(&device, &mut writes, &mut uploads, 3, true, 3).unwrap();
        assert_eq!(second.index_offset, count);
        assert_eq!(arena.take_grown(), (80 << 20) + 8);
        assert!(arena.index_delay.exact_after.is_none());
        arena.set_retryable(true);
        assert!(arena.reserve(&device, &mut writes, &mut uploads, 3, true, 3).is_none());
        assert_eq!(arena.take_grown(), 0);
        assert!(!arena.backoff.waiting());
        assert!(arena.index_delay.exact_after.is_some());
        // Expire the local deadline without sleeping. The streamed mesh
        // now gets the same exact fallback, once.
        arena.index_delay.exact_after = Some(Instant::now());
        let third = arena.reserve(&device, &mut writes, &mut uploads, 3, true, 3).unwrap();
        assert_eq!(third.index_offset, count + 4);
        assert_eq!(arena.take_grown(), (80 << 20) + 16);
        assert!(arena.index_delay.exact_after.is_none());
        assert!(arena.reserve(&device, &mut writes, &mut uploads, 3, true, 3).is_none());
        assert_eq!(arena.take_grown(), 0);
        writes.replay(&mut crate::writes::QueueSink(&queue));
        queue.submit([]);
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        assert!(pollster::block_on(scope.pop()).is_none());
    }

    #[test]
    #[ignore]
    fn record_growth_respects_the_whole_storage_binding_limit() {
        let _gpu = crate::test_gpu::lock();
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::VULKAN;
        let instance = wgpu::Instance::new(desc);
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("Vulkan adapter");
        let mut limits = adapter.limits();
        limits.max_buffer_size = 32 << 20;
        limits.max_storage_buffer_binding_size = 8 << 20;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: limits,
            ..Default::default()
        }))
        .expect("GPU device");
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut store = RecordStore::new(&device);
        let mut writes = GpuWrites::default();
        for i in 0..20_000 {
            store.alloc(DrawRecord {
                base_color: [i as f32, 1.0, 2.0, 3.0],
                ..Default::default()
            });
        }
        store.flush(&device, &mut writes);
        writes.replay(&mut crate::writes::QueueSink(&queue));
        queue.submit([]);
        let size = std::mem::size_of::<DrawRecord>() as u64;
        assert_eq!(store.buffer.size(), (8 << 20) / size * size);
        assert_eq!(store.gpu_slots(), (20_000, 0), "CPU-only records need no culling entries");
        assert_eq!(store.prev_models.size() / 64, store.buffer.size() / size);
        assert_eq!(store.generation, 1);
        // Read the last newly added record: growth must copy the old
        // records and upload the new ones after that copy in the journal.
        let out = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: crate::readback::readback_size(size),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&store.buffer, 19_999 * size, &out, 0, size);
        queue.submit([encoder.finish()]);
        out.map_async(wgpu::MapMode::Read, .., |r| r.expect("map"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        {
            let bytes = out.get_mapped_range(..).expect("mapped");
            assert_eq!(crate::readback::pods::<DrawRecord>(&bytes)[0].base_color[0], 19_999.0);
        }
        out.unmap();
        let previous = (store.buffer.clone(), store.prev_models.clone());
        let face = CullFace {
            object: 0,
            index_count: 3,
            ..CullFace::NONE
        };
        store.set_face(19_998, face);
        store.flush(&device, &mut writes);
        assert_eq!(store.gpu_slots(), (20_000, 19_999));

        while store.slot_count() < 30_000 {
            store.alloc(DrawRecord::default());
        }
        // The extra faces fit, but their records exceed the binding limit.
        store.set_face(29_999, face);
        store.flush(&device, &mut writes);
        let capacity = (store.buffer.size() / size) as usize;
        assert_eq!(store.faces.gpu_len(), 30_000);
        assert_eq!(store.gpu_slots(), (capacity, capacity));
        writes.replay(&mut crate::writes::QueueSink(&queue));
        queue.submit([]);
        assert_eq!((&store.buffer, &store.prev_models), (&previous.0, &previous.1));
        assert_eq!(store.generation, 1);
        let entries: Vec<_> = (0..2)
            .map(|binding| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            })
            .collect();
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &entries,
        });
        let _binding = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("record binding limit"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: store.buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: store.prev_models.as_entire_binding(),
                },
            ],
        });
        assert!(pollster::block_on(scope.pop()).is_none());
    }

    /// A face built again keeps its record (`renew`): the slot is the one it
    /// had, no slot is freed nor handed out, the record reads as the new one
    /// and its culling entry as a record handed out has it. Its previous
    /// model stays the slot's (the same face, a frame ago), unless the new
    /// record is placed another way. Needs a GPU, so not run by check.ps1:
    /// `cargo test --workspace a_renewed_record -- --ignored`.
    #[test]
    #[ignore]
    fn a_renewed_record_keeps_its_slot() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (device, _queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        let mut store = RecordStore::new(&device);
        let record = |i: u32| DrawRecord {
            base_color: [i as f32, 1.0, 2.0, 3.0],
            ..Default::default()
        };
        let (a, b) = (store.alloc(record(1)), store.alloc(record(2)));
        let drawn = CullFace {
            index_count: 3,
            ..CullFace::NONE
        };
        store.set_face(a, drawn);
        store.set_face(b, drawn);
        store.flush(&device, &mut GpuWrites::default());
        assert!(store.fresh.is_empty());
        // both faces of an object built again, in their order
        store.renew(a, record(10), None);
        store.renew(b, record(20), None);
        assert_eq!(store.get(a).map(|r| r.base_color[0]), Some(10.0));
        assert_eq!(store.get(b).map(|r| r.base_color[0]), Some(20.0));
        assert_eq!(store.live(), 2);
        assert_eq!(store.faces.get(a as usize), Some(&CullFace::NONE));
        assert!(store.fresh.is_empty(), "the same face keeps the model it had a frame ago");
        // (a slot freed and handed out again would be one of theirs)
        let c = store.alloc(record(3));
        assert!(c != a && c != b);
        // placed from an anchor now: what the slot's model was says nothing
        // of where this record was
        let mut anchored = record(11);
        anchored.set_anchor(Some(5));
        store.renew(a, anchored, None);
        assert!(store.fresh.contains(&a));

        // A draw keeps the slot across material and palette changes. Its
        // shader choice must follow the record that is actually uploaded.
        use crate::types::BlendClass::{Diffuse, Legacy, Pbr};
        use crate::types::{BlendMaterial::*, PALETTE_STRIDE, flags};
        let mut glass = record(12);
        glass.flags[0] = flags::ALPHA_BLEND;
        store.renew(a, glass, None);
        assert_eq!(store.blend_material(a), (Static(Diffuse), glass.tex[0]));
        glass.tex[0] = 73;
        store.set_if_changed(a, glass);
        assert_eq!(store.blend_material(a), (Static(Diffuse), 73));
        store.set_rez(a, [0, crate::types::rez_mode::HOLOGRAM, 0, 0]);
        assert_eq!(store.blend_material(a).0, Full);
        store.set_rez(a, [0; 4]);
        assert_eq!(store.blend_material(a), (Static(Diffuse), 73));
        store.set_portal_clip(a, Some(crate::PortalClip { data: [0.0; 4] }));
        assert_eq!(store.blend_material(a).0, Full);
        store.set_portal_clip(a, None);
        assert_eq!(store.blend_material(a), (Static(Diffuse), 73));
        store.set_placement(a, glass.model, Some(PALETTE_STRIDE + 5));
        assert_eq!(store.blend_material(a).0, Palette(Diffuse, 1));
        store.set_placement(a, glass.model, None);
        assert_eq!(store.blend_material(a).0, Static(Diffuse));
        glass.flags[0] |= flags::LEGACY_MAT;
        store.set_if_changed(a, glass);
        assert_eq!(store.blend_material(a).0, Static(Legacy));
        glass.flags[0] = flags::ALPHA_BLEND | flags::PBR;
        glass.legacy[3] = -1.0;
        store.set_if_changed(a, glass);
        assert_eq!(store.blend_material(a).0, Full);
        glass.legacy[3] = 0.0;
        store.set_if_changed(a, glass);
        assert_eq!(store.blend_material(a).0, Static(Pbr));
        store.set(
            a,
            DrawRecord {
                flags: [glass.flags[0] | flags::SKINNED, 2 * PALETTE_STRIDE, 0, 0],
                ..glass
            },
        );
        assert_eq!(store.blend_material(a).0, Palette(Pbr, 2));
        store.free(a);
        assert_eq!(store.blend_material(a).0, Full);
        assert_eq!(store.blend_material(u32::MAX).0, Full);
        assert_eq!(store.alloc(glass), a);
        assert_eq!(store.blend_material(a), (Static(Pbr), 73));

        // A late texture change affects only the next packet.
        store.flush(&device, &mut GpuWrites::default());
        assert_eq!(store.packet_material(a), (Static(Pbr), 73));
        glass.tex[0] = 74;
        glass.base_color[3] = 0.3;
        store.set(a, glass);
        assert_eq!(store.packet_material(a).0, Full);
        assert_eq!(store.packet_coverage(a), RiggedCoverage::Opaque);
        store.flush(&device, &mut GpuWrites::default());
        assert_eq!(store.packet_material(a), (Static(Pbr), 74));
        assert_eq!(store.packet_coverage(a), RiggedCoverage::Fringe);
    }

    /// GPU round trip of the draw records across growths of their buffer:
    /// what the old buffer held is copied on the GPU, the records changed
    /// or added in the same frame are written after it, and every record
    /// reads back as its mirror. Needs a GPU, so not run by check.ps1:
    /// `cargo test -p aurora-render records_grow -- --ignored`.
    #[test]
    #[ignore]
    fn records_grow_on_the_gpu() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        let mut store = RecordStore::new(&device);
        let mut writes = GpuWrites::default();
        let record = |i: u32| DrawRecord {
            base_color: [i as f32, 1.0, 2.0, 3.0],
            tex: [i, i + 1, i + 2, i + 3],
            ..Default::default()
        };
        let first_size = store.buffer.size();
        let mut ids = Vec::new();
        // three frames: within the first buffer, across one growth, across two
        for count in [10_000u32, 20_000, 70_000] {
            // records of the earlier frames change in the frame of the growth
            for &id in ids.iter().step_by(97) {
                store.set(id, record(id + 1_000_000));
            }
            while (ids.len() as u32) < count {
                let i = ids.len() as u32;
                ids.push(store.alloc(record(i)));
            }
            // a frame: the journal replayed in order (the growth copy
            // between the writes before it and those after), then a submit
            store.flush(&device, &mut writes);
            writes.replay(&mut crate::writes::QueueSink(&queue));
            queue.submit([]);
        }
        assert!(store.buffer.size() >= first_size * 4 && store.generation == 2);
        let size = (ids.len() * std::mem::size_of::<DrawRecord>()) as u64;
        let out = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: crate::readback::readback_size(size),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        enc.copy_buffer_to_buffer(&store.buffer, 0, &out, 0, size);
        queue.submit([enc.finish()]);
        out.map_async(wgpu::MapMode::Read, .., |r| r.expect("map"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let bytes = out.get_mapped_range(..).expect("mapped").to_vec();
        let got = crate::readback::pods::<DrawRecord>(&bytes);
        for &id in &ids {
            let expected = store.get(id).copied().expect("record");
            assert!(
                bytemuck::bytes_of(&got[id as usize]) == bytemuck::bytes_of(&expected),
                "record {id}"
            );
        }
        // (and the mirror holds what was set)
        assert_eq!(store.get(97).map(|r| r.tex[0]), Some(1_000_097));
        assert_eq!(store.get(69_999).map(|r| r.tex[0]), Some(69_999));
    }

    /// What the first use of a new buffer costs, by size: the measurement
    /// behind the comment of `GeometryArena`. Needs a GPU, prints its times:
    /// `cargo test -p aurora-render new_buffer_first_use -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn new_buffer_first_use() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        })) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .expect("GPU device");
        eprintln!("{}", adapter.get_info().name);
        let make = |mb: u64| GeometryArena::make(&device, "test", mb << 20, wgpu::BufferUsages::VERTEX);
        let timed = |work: &dyn Fn()| {
            let t = std::time::Instant::now();
            work();
            queue.submit([]);
            device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            t.elapsed().as_secs_f64() * 1e3
        };
        let source = make(64);
        timed(&|| queue.write_buffer(&source, 0, &[0u8; 4]));
        for mb in [256u64, 512, 1024] {
            let buffer = make(mb);
            let first = timed(&|| queue.write_buffer(&buffer, 0, &[0u8; 4]));
            let second = timed(&|| queue.write_buffer(&buffer, 8, &[0u8; 4]));
            let copy = timed(&|| {
                let mut enc = device.create_command_encoder(&Default::default());
                enc.copy_buffer_to_buffer(&source, 0, &buffer, (mb - 32) << 20, 32 << 20);
                queue.submit([enc.finish()]);
            });
            eprintln!("{mb} MB: first use {first:.2} ms, second {second:.2} ms, 32 MB copied into it {copy:.2} ms");
            assert!(second < first, "the first use of a buffer is the one that costs");
        }
    }

    #[test]
    fn a_full_buffer_doubles_until_the_mesh_fits() {
        let max = 1 << 26;
        assert_eq!(grown_capacity(1000, 10, max), Some(2000));
        // a mesh larger than the buffer: doubled again
        assert_eq!(grown_capacity(1000, 2500, max), Some(4000));
        // capped at the largest buffer, as long as the mesh fits there
        assert_eq!(grown_capacity(max / 2 + 10, 100, max), Some(max));
        assert_eq!(grown_capacity(max - 50, 100, max), None);
        assert_eq!(grown_capacity(max, 1, max), None);
    }

    #[test]
    fn a_modest_card_caps_remembered_geometry_and_pressure_stops_speculation() {
        let m = 1 << 20;
        let remembered = (19 * m, 80 * m);
        let ahead = |pressure| {
            (
                VERTICES.ahead(VERTICES.initial, remembered.0, u32::MAX, pressure),
                INDICES.ahead(INDICES.initial, remembered.1, u32::MAX - 1, pressure),
            )
        };
        assert_eq!(ahead(0), remembered);
        assert_eq!(ahead(1), (9 * m, 40 * m));
        let bytes = |(v, i): (u32, u32)| v as u64 * (VERTEX_SIZE + SKIN_SIZE) + i as u64 * 2;
        assert_eq!(bytes(ahead(0)) >> 20, 844);
        assert_eq!(bytes(ahead(1)) >> 20, 404);
        assert_eq!(ahead(2), (VERTICES.initial, INDICES.initial));
        assert_eq!(VERTICES.ahead(12 * m, remembered.0, u32::MAX, 1), 12 * m);
        assert_eq!(VERTICES.ahead(2 * m, remembered.0, 5 * m, 1), 5 * m);
    }

    #[test]
    fn small_card_growth_limits_the_copy_and_eventually_falls_back_to_one_mesh() {
        let old = 40 << 20;
        let mut indices = RangeAllocator::new(old);
        assert_eq!(indices.alloc(old), Some(0));
        let sizes = |pressure, exact| INDICES.growth(&indices, 6, u32::MAX - 1, pressure, exact).unwrap().sizes;
        assert_eq!(sizes(0, false), fallback_capacities(old, 6, 2 * old, 2));
        assert_eq!(sizes(1, false)[0], 60 << 20);
        assert_eq!(sizes(2, false)[0], 50 << 20);
        for tries in [sizes(1, false), sizes(2, false), sizes(2, true)] {
            assert_eq!(tries.len(), 3);
            assert!(tries.windows(2).all(|pair| pair[0] > pair[1]));
            assert!(tries.iter().all(|cap| cap % 2 == 0));
        }
        assert_eq!(sizes(1, false).last(), Some(&(old + 6)));
        assert_eq!(sizes(2, false).last(), Some(&(old + old / 32)));
        assert_eq!(sizes(2, true).last(), Some(&(old + 6)));
        assert_eq!(INDICES.growth(&indices, old, 2 * old, 2, false).unwrap().sizes, [2 * old]);
        let capped = INDICES.growth(&indices, 6, old + 6, 2, false).unwrap();
        assert_eq!(capped.sizes, [old + 6]);
        assert!(!capped.defer_exact);
        assert!(INDICES.growth(&indices, 6, old + 4, 2, false).is_none());
        assert!(INDICES.growth(&indices, u32::MAX - 1, u32::MAX - 1, 2, false).is_none());
    }

    #[test]
    fn a_large_stream_reuses_holes_while_small_copies_wait_then_can_make_progress() {
        // A 300 MiB vertex buffer and its parallel 150 MiB skin buffer.
        // A new mesh would exceed the free tail by only one vertex.
        let old = (300 << 20) / VERTEX_SIZE as u32;
        let mut v = RangeAllocator::new(old);
        assert_eq!(v.alloc(old - 999), Some(0));
        assert_eq!(v.alloc(1_000), None);
        let mut delay = GrowthDelay::default();
        let start = Instant::now();
        let plan = |v: &RangeAllocator, delay: &GrowthDelay, retryable, seconds| {
            let now = start + Duration::from_secs(seconds);
            VERTICES.growth(v, 1_000, u32::MAX, 2, delay.allow_exact(retryable, now)).unwrap()
        };
        let first = plan(&v, &delay, true, 0);
        assert_eq!(first.sizes.last(), Some(&(old + old / 32)));
        assert!(first.defer_exact && !delay.waiting(&first, start));
        delay.defer(start);
        let before = start + Duration::from_secs(5);
        assert!(delay.waiting(&plan(&v, &delay, true, 5), before));
        let prim = plan(&v, &delay, false, 5);
        assert!(!delay.waiting(&prim, before));
        assert_eq!(prim.sizes.last(), Some(&(old + 1)));
        // Releasing pressure or asking for a substantial growth also
        // bypasses the delay, even on a retryable level.
        let modest = VERTICES.growth(&v, 1_000, u32::MAX, 1, false).unwrap();
        assert!(!delay.waiting(&modest, before));
        let need = old / 8;
        let large = VERTICES.growth(&v, need, u32::MAX, 2, false).unwrap();
        assert!(!delay.waiting(&large, before));
        assert_eq!(large.sizes.last(), Some(&(old - 999 + need)));
        v.free(100, 1_000);
        assert_eq!(v.alloc(1_000), Some(100));
        let resumed = plan(&v, &delay, true, 6);
        assert!(!resumed.defer_exact);
        let last = *resumed.sizes.last().unwrap();
        assert_eq!(last, old + 1);
        v.grow(last);
        assert_eq!(v.alloc(1_000), Some(old - 999));
        assert_eq!(v.used(), last);
        // A fresh growth does not inherit the previous exception.
        assert_eq!(plan(&v, &GrowthDelay::default(), true, 6).sizes.last(), Some(&(last + last / 32)));
    }

    #[test]
    fn the_last_resort_joins_the_free_tail_but_does_not_count_other_holes() {
        let mut v = RangeAllocator::new(100);
        assert_eq!(v.alloc(90), Some(0));
        v.free(30, 12);
        assert_eq!(v.alloc(18), None);
        assert!(VERTICES.growth(&v, 18, 107, 2, false).is_none());
        let tries = VERTICES.growth(&v, 18, 108, 2, false).unwrap().sizes;
        assert_eq!(tries, [108]);
        v.grow(tries[0]);
        assert_eq!(v.alloc(18), Some(90));
        assert_eq!(v.alloc(12), Some(30));
    }

    #[test]
    fn growth_ahead_rounds_to_whole_steps_and_never_shrinks() {
        let step = 1 << 20;
        let max = 64 * step;
        assert_eq!(ahead_capacity(2 * step, step, max), None);
        assert_eq!(ahead_capacity(2 * step, 2 * step, max), None);
        assert_eq!(ahead_capacity(2 * step + step / 2, 2 * step + 1, max), None);
        assert_eq!(ahead_capacity(2 * step, 2 * step + 1, max), Some(3 * step));
        assert_eq!(ahead_capacity(2 * step, 20 * step - 7, max), Some(20 * step));
        assert_eq!(ahead_capacity(2 * step, 100 * step, max), Some(max));
        assert_eq!(ahead_capacity(max, 100 * step, max), None);
    }

    #[test]
    fn growth_ahead_stays_within_the_budget_left() {
        const MB: u64 = 1 << 20;
        let per_vertex = VERTEX_SIZE + SKIN_SIZE;
        // the log's case: 2 M → 30.4 M vertices, 8 M → 138 M indices
        let (v, i) = ((2_097_152, 30_408_704), (8_388_608, 138_412_032));
        let whole = 30_408_704 * per_vertex + 138_412_032 * 2;
        assert_eq!(ahead_within(v, i, whole), (v.1, i.1));
        // half of it allowed: a fraction of each growth, within it
        let (nv, ni) = ahead_within(v, i, whole / 2);
        assert!(nv > v.0 && nv < v.1 && ni > i.0 && ni < i.1 && ni % 2 == 0);
        assert!(nv as u64 * per_vertex + ni as u64 * 2 <= whole / 2);
        // nothing left: no growth ahead at all
        assert_eq!(ahead_within(v, i, 0), (v.0, i.0));
        assert_eq!(ahead_within(v, i, 10 * MB), (v.0, i.0));
        // a buffer already large enough costs nothing
        assert_eq!(ahead_within((5, 5), (8, 1000), 2000), (5, 1000));
    }

    #[test]
    fn allocator_coalesces() {
        let mut a = RangeAllocator::new(100);
        let x = a.alloc(10).unwrap();
        let y = a.alloc(20).unwrap();
        let z = a.alloc(30).unwrap();
        assert_eq!((x, y, z), (0, 10, 30));
        a.free(y, 20);
        a.free(x, 10);
        assert_eq!(a.alloc(30), Some(0));
        a.free(0, 30);
        a.free(z, 30);
        assert_eq!(a.alloc(100), Some(0));
        assert_eq!(a.alloc(1), None);
        a.grow(200);
        assert_eq!(a.alloc(100), Some(100));
    }

    /// Free ranges of an allocator, by offset, checked against its index
    /// by length.
    fn free_ranges(a: &RangeAllocator) -> Vec<(u32, u32)> {
        let by_len: BTreeSet<(u32, u32)> = a.free.iter().map(|(&off, &len)| (len, off)).collect();
        assert_eq!(by_len, a.by_len, "index by length out of step");
        a.free.iter().map(|(&off, &len)| (off, len)).collect()
    }

    #[test]
    fn allocator_takes_the_smallest_range_that_fits() {
        let mut a = RangeAllocator::new(1000);
        let blocks: Vec<u32> = [100, 50, 100, 20, 100, 50, 100].iter().map(|&l| a.alloc(l).unwrap()).collect();
        assert_eq!(blocks, [0, 100, 150, 250, 270, 370, 420]);
        // holes of 50, 20 and 50 between kept blocks, and the tail of 480
        a.free(100, 50);
        a.free(250, 20);
        a.free(370, 50);
        assert_eq!(free_ranges(&a), [(100, 50), (250, 20), (370, 50), (520, 480)]);
        // the smallest that fits, not the first
        assert_eq!(a.alloc(20), Some(250));
        // equal sizes: the lowest offset; the rest of the hole stays free
        assert_eq!(a.alloc(30), Some(100));
        assert_eq!(free_ranges(&a), [(130, 20), (370, 50), (520, 480)]);
        assert_eq!(a.alloc(60), Some(520));
        assert_eq!(a.alloc(1000), None);
        assert_eq!(a.used(), 100 * 4 + 20 + 30 + 60);
    }

    #[test]
    fn allocator_stays_consistent_under_churn() {
        let mut state = 7u64;
        let mut rnd = |m: u32| {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((state >> 33) as u32) % m
        };
        let mut a = RangeAllocator::new(50_000);
        let mut live: Vec<(u32, u32)> = Vec::new();
        for step in 0..5000 {
            let kind = rnd(4);
            if kind > 1 || live.is_empty() {
                let len = 1 + rnd(200);
                if let Some(off) = a.alloc(len) {
                    live.push((off, len));
                }
            } else if kind == 1 {
                // this very part of a free range
                let ranges = free_ranges(&a);
                if let Some(&(off, len)) = ranges.get(rnd(ranges.len().max(1) as u32) as usize) {
                    let from = rnd(len);
                    let taken = (off + from, 1 + rnd((len - from).min(200)));
                    a.take_at(taken.0, taken.1);
                    live.push(taken);
                }
            } else {
                let (off, len) = live.swap_remove(rnd(live.len() as u32) as usize);
                a.free(off, len);
            }
            if step % 250 == 0 {
                // no overlap between live blocks and free ranges, nothing lost
                let mut all: Vec<(u32, u32)> = live.iter().copied().chain(free_ranges(&a)).collect();
                all.sort_unstable();
                let mut at = 0;
                for (off, len) in all {
                    assert_eq!(off, at, "gap or overlap at step {step}");
                    at = off + len;
                }
                assert_eq!(at, a.capacity());
                assert_eq!(a.used(), live.iter().map(|l| l.1).sum::<u32>());
                // free neighbours are always merged
                let free = free_ranges(&a);
                assert!(free.windows(2).all(|w| w[0].0 + w[0].1 < w[1].0));
            }
        }
    }
}
