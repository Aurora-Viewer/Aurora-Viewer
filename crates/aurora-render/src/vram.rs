// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llwindow/llwindowwin32.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Video memory as it is now: what the system lets this process use of the
//! GPU's memory (VK_EXT_memory_budget), and what the process holds there.
//! Integrated GPUs can expose a small device-local heap and a separate
//! host-visible system heap; both are included without counting a unified
//! heap twice. The texture streamer keeps what it holds under that budget
//! (`scene/texture_budget.rs` in the viewer).
//!
//! Why not the size of the heap, read once at startup: other programs share
//! the card (a second viewer, a browser), and past the budget Windows moves
//! allocations to system memory. Render targets created there, after a
//! settings change for instance, made a frame cost 85 ms of GPU time instead
//! of 4. Firestorm takes its video memory figure from the same system
//! budget on Windows (the `Budget` of QueryVideoMemoryInfo, in
//! indra/llwindow/llwindowwin32.cpp), read once; here it is read again as
//! it changes.
//!
//! Two measures of what the process holds: `usage` is what the driver
//! counts, the memory blocks wgpu's allocator took from it and the texture
//! pages' memory of their own (dedicated.rs); `allocated` is the textures
//! and buffers alive in all that. The difference is the free room of the
//! blocks, which goes back to the driver only once every resource in a
//! block is gone. Texture pages used to be carved out of those blocks too:
//! on the grid, 3.9 GB of pages freed brought `usage` down by 1 GB only,
//! and the viewer could stay past the budget with its textures lowered.
//! They now give their memory back as they go, and the texture budget
//! counts `usage` (scene/texture_budget.rs in the viewer).
//!
//! The budget given out is the lowest the driver reported over the last
//! minute ([`BudgetFloor`]): a drop counts at once, a rise once it has held
//! for [`BUDGET_WINDOW`]. The driver's figure follows the viewer's own
//! usage: on the grid (RTX 5070, 12 GB, a busy region) it read 10.3 GB
//! while the textures were loaded and 11.2 GB as soon as they were lowered
//! (8.4 and 11.2 GB with a second viewer open), so the texture target swung
//! between 2.7 and 4.9 GB, the pressure went 0 -> 1 -> 0 every few seconds
//! to minutes, and thousands of textures were lowered and loaded again each
//! time (10,219 in 40 s, #1557).
//!
//! Past the budget the viewer has only its textures to give back: two
//! viewers on that card, 6.6 and 5.9 GB, overfilled it, and Windows moved
//! memory to system RAM (GPU frames of 1 s, then a device lost).
//!
//! wgpu keeps the extension from its own use on RADV, every AMD GPU under
//! Linux: it turns a budget into allocation failures, and RADV before
//! Mesa 26.2.0 charges an imported dmabuf to one heap and credits it to
//! another (gfx-rs/wgpu#9742, mesa#15725; the viewer imports none). That
//! removes it from the list wgpu keeps, not from the driver, so the
//! driver's list is asked here ([`lists_memory_budget`]). A device-level
//! extension's physical-device queries need no logical device with it
//! enabled, and the viewer only reads the figures. A wrapped figure is no
//! reading ([`plausible`]).

#[cfg(not(target_os = "macos"))]
use ash::vk;
use std::sync::Arc;
use std::time::Duration;

/// Driver budget and usage for the heaps the texture streamer can use:
/// `budget` / `usage` aggregate the dedicated and separate shared heaps,
/// `allocated` is the process's live textures and buffers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoMemory {
    /// Aggregate driver budget for the selected device-local and, on an
    /// integrated GPU, separate host-visible system heaps.
    pub budget: u64,
    /// Aggregate driver usage on those heaps.
    pub usage: u64,
    pub allocated: u64,
    /// The integrated GPU's host-visible system-heap budget, if separate
    /// from its device-local heap. Zero for discrete GPUs.
    pub shared_budget: u64,
    /// Of `usage`, what goes back in a moment: the meshes that were there twice
    /// when the driver was asked (geometry_memory.rs).
    pub passing: u64,
}

/// The memories of an integrated GPU apart, as the driver gave them at
/// the last reading, in bytes (`used`, `budget`): [`VideoMemory`] holds
/// the sums of the first two, where a full one does not show (#6984). A
/// memory the GPU does not have, or whose figures were not usable, is None.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SplitMemory {
    /// The memory set aside for the GPU. None on a unified heap.
    pub dedicated: Option<(u64, u64)>,
    /// The memory it shares with the PC. AMD's drivers can give one heap
    /// that holds the memory set aside too.
    pub shared: Option<(u64, u64)>,
    /// The heaps in neither of the two, nor in their sums ([`left_out`]).
    pub left_out: Option<(u64, u64)>,
}

impl SplitMemory {
    /// None on a discrete card, whose sum is its own memory already.
    fn of(integrated: bool, reading: Reading) -> Option<Self> {
        let (dedicated_budget, dedicated_usage, shared_budget, shared_usage) = reading.heaps;
        let memory = |usage, budget| (budget > 0).then_some((usage, budget));
        integrated.then_some(SplitMemory {
            dedicated: memory(dedicated_usage, dedicated_budget),
            shared: memory(shared_usage, shared_budget),
            left_out: reading.left_out,
        })
    }
}

/// What the driver answered at one reading, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Reading {
    /// dedicated budget and usage, shared budget and usage ([`HeapRoles`])
    heaps: (u64, u64, u64, u64),
    /// used and budget of the heaps with neither role ([`left_out`]), for
    /// the crash report only
    left_out: Option<(u64, u64)>,
}

impl From<(u64, u64, u64, u64)> for Reading {
    fn from(heaps: (u64, u64, u64, u64)) -> Self {
        Reading { heaps, left_out: None }
    }
}

/// The distinct heaps used by the GPU. A unified integrated heap which is
/// both device-local and host-visible is classified as shared once, not
/// counted as both dedicated and shared.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg(not(target_os = "macos"))]
struct HeapRoles {
    dedicated: Option<usize>,
    shared: Option<usize>,
}

#[cfg(not(target_os = "macos"))]
fn heap_roles(memory: &vk::PhysicalDeviceMemoryProperties, integrated: bool) -> HeapRoles {
    let heaps = memory.memory_heaps_as_slice();
    let types = memory.memory_types_as_slice();
    let host_visible = |heap: usize| {
        types
            .iter()
            .any(|ty| ty.heap_index as usize == heap && ty.property_flags.contains(vk::MemoryPropertyFlags::HOST_VISIBLE))
    };
    let device_local = heaps
        .iter()
        .enumerate()
        .filter(|(_, heap)| heap.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL))
        .map(|(index, heap)| (index, heap.size))
        .collect::<Vec<_>>();
    if !integrated {
        let dedicated = device_local.iter().max_by_key(|(_, size)| size).map(|&(i, _)| i);
        return HeapRoles { dedicated, shared: None };
    }
    // On an integrated GPU, DEVICE_LOCAL says that the device can access the
    // heap efficiently; it does not mean that the heap is dedicated VRAM.
    // Prefer a non-host-visible local heap as dedicated, and classify a
    // distinct host-visible heap as shared even when it is also DEVICE_LOCAL.
    let dedicated = device_local
        .iter()
        .filter(|(index, _)| !host_visible(*index))
        .max_by_key(|(_, size)| size)
        .map(|&(i, _)| i);
    let shared = heaps
        .iter()
        .enumerate()
        .filter(|(index, _)| Some(*index) != dedicated && host_visible(*index))
        .max_by_key(|(_, heap)| heap.size)
        .map(|(index, _)| index);
    if let Some(shared) = shared {
        return HeapRoles {
            dedicated,
            shared: Some(shared),
        };
    }
    // A single unified pool may be DEVICE_LOCAL and host-visible. Count it
    // once as shared system RAM rather than adding it to itself.
    if let Some((index, _)) = device_local
        .iter()
        .filter(|(index, _)| host_visible(*index))
        .max_by_key(|(_, size)| size)
    {
        return HeapRoles {
            dedicated,
            shared: Some(*index),
        };
    }
    HeapRoles { dedicated, shared: None }
}

/// The (budget, usage) of a heap; a heap whose figures are not usable
/// (`plausible`: nothing filled in, or a wrapped figure) counts as no heap,
/// so the others still read.
#[cfg(not(target_os = "macos"))]
fn heap_figures(budget: &vk::PhysicalDeviceMemoryBudgetPropertiesEXT<'_>, heap: usize) -> Option<(u64, u64)> {
    Some((*budget.heap_budget.get(heap)?, *budget.heap_usage.get(heap)?)).filter(|&(budget, usage)| plausible(budget, usage))
}

/// The (used, budget) of the heaps [`heap_roles`] gives no role. AMD's
/// drivers have one on an integrated GPU, in two layouts:
/// - three heaps, the usual one on Windows: the card's own, the PC's, and
///   256 MB of the card's that the CPU can write to. The last has no role,
///   and it is where the allocator puts mapped buffers first
///   ([`mappable_heap_bytes`]);
/// - two heaps, the memory set aside and the shared one added up, then two
///   thirds given as the card's and one as the PC's (RADV, and AMD's own
///   driver on some PCs). The third has no role.
///
/// No layout known has two of them; two would be added up.
#[cfg(not(target_os = "macos"))]
fn left_out(budget: &vk::PhysicalDeviceMemoryBudgetPropertiesEXT<'_>, heap_count: usize, roles: HeapRoles) -> Option<(u64, u64)> {
    (0..heap_count)
        .filter(|&heap| Some(heap) != roles.dedicated && Some(heap) != roles.shared)
        .filter_map(|heap| heap_figures(budget, heap))
        .map(|(budget, usage)| (usage, budget))
        .reduce(|a, b| (a.0.saturating_add(b.0), a.1.saturating_add(b.1)))
}

/// The driver's answer by the heaps' roles; None when no heap with a role
/// has usable figures.
#[cfg(not(target_os = "macos"))]
fn reading(budget: &vk::PhysicalDeviceMemoryBudgetPropertiesEXT<'_>, heap_count: usize, roles: HeapRoles) -> Option<Reading> {
    let sample = |heap: Option<usize>| heap.and_then(|i| heap_figures(budget, i)).unwrap_or((0, 0));
    let (dedicated_budget, dedicated_usage) = sample(roles.dedicated);
    let (shared_budget, shared_usage) = sample(roles.shared);
    (dedicated_budget > 0 || shared_budget > 0).then(|| Reading {
        heaps: (dedicated_budget, dedicated_usage, shared_budget, shared_usage),
        left_out: left_out(budget, heap_count, roles),
    })
}

/// Physical heap capacities in MiB for startup diagnostics and settings.
/// The result is `(dedicated, shared)`; an integrated unified heap appears
/// only in the shared value.
#[cfg(not(target_os = "macos"))]
pub fn heap_sizes_mb(adapter: &wgpu::Adapter) -> Option<(Option<u64>, Option<u64>)> {
    let info = adapter.get_info();
    // SAFETY: the hal adapter is borrowed only for this physical-device query.
    let hal = unsafe { adapter.as_hal::<wgpu::hal::api::Vulkan>() }?;
    // SAFETY: a read-only query of the physical device the hal adapter
    // holds, valid from any thread.
    let memory = unsafe {
        hal.shared_instance()
            .raw_instance()
            .get_physical_device_memory_properties(hal.raw_physical_device())
    };
    let roles = heap_roles(&memory, info.device_type == wgpu::DeviceType::IntegratedGpu);
    let heaps = memory.memory_heaps_as_slice();
    let mb = |index: Option<usize>| index.map(|i| heaps[i].size / (1 << 20));
    Some((mb(roles.dedicated), mb(roles.shared)))
}

#[cfg(target_os = "macos")]
pub fn heap_sizes_mb(_adapter: &wgpu::Adapter) -> Option<(Option<u64>, Option<u64>)> {
    None
}

/// Size of the video memory the CPU can map: the heap of the first memory
/// type that is `DEVICE_LOCAL`, `HOST_VISIBLE` and `HOST_COHERENT`, the
/// one the allocator tries first for every mappable buffer (gpu-allocator's
/// `CpuToGpu`, `find_memorytype_index`: first match in index order). On a
/// discrete GPU with no Resizable BAR this is a heap of its own of about
/// 256 MB, the PCI window the whole desktop shares (#2171), and AMD's
/// Windows driver has one of 256 MB on many integrated GPUs too
/// ([`left_out`]); with Resizable BAR, or on another integrated GPU, it is
/// the heap that holds the video memory. None when the driver has no such
/// type: mapped buffers then live in system memory.
#[cfg(not(target_os = "macos"))]
fn mappable_heap_bytes(memory: &vk::PhysicalDeviceMemoryProperties) -> Option<u64> {
    let mappable = vk::MemoryPropertyFlags::DEVICE_LOCAL | vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
    let ty = memory
        .memory_types_as_slice()
        .iter()
        .find(|ty| ty.property_flags.contains(mappable))?;
    memory.memory_heaps_as_slice().get(ty.heap_index as usize).map(|heap| heap.size)
}

/// [`mappable_heap_bytes`] of this adapter, in MB; `AURORA_MAPPABLE_MB`
/// replaces the reading (a card with no Resizable BAR on one that has it).
pub fn mappable_mb(adapter: &wgpu::Adapter) -> Option<u64> {
    mappable_override(std::env::var("AURORA_MAPPABLE_MB").ok().as_deref()).or_else(|| mappable_mb_of(adapter))
}

/// The value of `AURORA_MAPPABLE_MB`, in MB; anything but a whole number
/// leaves the adapter's reading.
fn mappable_override(value: Option<&str>) -> Option<u64> {
    value?.trim().parse().ok()
}

#[cfg(not(target_os = "macos"))]
fn mappable_mb_of(adapter: &wgpu::Adapter) -> Option<u64> {
    // SAFETY: the hal adapter is borrowed only for this physical-device query.
    let hal = unsafe { adapter.as_hal::<wgpu::hal::api::Vulkan>() }?;
    // SAFETY: a read-only query of the physical device the hal adapter
    // holds, valid from any thread.
    let memory = unsafe {
        hal.shared_instance()
            .raw_instance()
            .get_physical_device_memory_properties(hal.raw_physical_device())
    };
    mappable_heap_bytes(&memory).map(|bytes| bytes >> 20)
}

/// Whether `adapter` shares unified CPU/GPU memory with full-speed coherent
/// access (Apple Silicon Macs).
#[cfg(target_os = "macos")]
pub fn unified_memory(adapter: &wgpu::Adapter) -> bool {
    use objc2_metal::MTLDevice;
    // SAFETY: the hal adapter is borrowed only for this read-only property query.
    let Some(hal) = (unsafe { adapter.as_hal::<wgpu::hal::api::Metal>() }) else {
        return false;
    };
    hal.raw_device().hasUnifiedMemory()
}

/// Whether `adapter` shares unified CPU/GPU memory (macOS Apple Silicon only).
#[cfg(not(target_os = "macos"))]
pub fn unified_memory(_adapter: &wgpu::Adapter) -> bool {
    false
}

#[cfg(target_os = "macos")]
fn mappable_mb_of(adapter: &wgpu::Adapter) -> Option<u64> {
    use objc2_metal::MTLDevice;
    // SAFETY: the hal adapter is borrowed only for this read-only property query.
    let hal = unsafe { adapter.as_hal::<wgpu::hal::api::Metal>() }?;
    let device = hal.raw_device();
    if !device.hasUnifiedMemory() {
        return None;
    }
    let bytes = device.recommendedMaxWorkingSetSize();
    (bytes > 0).then_some(bytes >> 20)
}

/// A card with less memory than this has little: the pictures made on this PC
/// for it are smaller (`upload::PoolSize::Small`), and so is the first page of
/// each size of texture.
pub const SMALL_CARD_MB: u64 = 4096;

/// Under this much mappable video memory, the staging memory keeps to 64 MB
/// where it is in chunks (`upload::PoolSize::Window`): 256 MB would fill a
/// 256 MB window alone, and the other programs' mappings then fail (#2171).
pub const SMALL_MAPPABLE_MB: u64 = 1024;

/// AURORA_VRAM_BUDGET_MB: the driver's budget taken as this many megabytes
/// (a smaller card on a large one: the texture budget, the Performance
/// window's warning).
fn forced_budget() -> Option<u64> {
    static FORCED: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *FORCED.get_or_init(|| {
        let mb: u64 = std::env::var("AURORA_VRAM_BUDGET_MB").ok()?.trim().parse().ok()?;
        Some(mb.clamp(256, 1 << 20) << 20)
    })
}

/// The budget frame generation's gate and the captures' Ray Reconstruction
/// admit by: AURORA_VRAM_BUDGET_MB
/// (`forced`) when it is lower than the driver's, to test the refusal, never
/// when it is higher (its feature would be made where the driver has no room).
fn gate_budget(forced: Option<u64>, driver: u64) -> u64 {
    forced.map_or(driver, |forced| forced.min(driver))
}

/// How long a higher budget must hold before it is given out (module).
pub const BUDGET_WINDOW: std::time::Duration = std::time::Duration::from_secs(60);

/// The lowest value of the last [`BUDGET_WINDOW`]: the readings that could
/// still be the lowest, oldest first, each lower than the next (a sliding
/// minimum, constant time per reading).
#[derive(Debug)]
pub struct SlidingMin<T> {
    readings: std::collections::VecDeque<(std::time::Instant, T)>,
}

impl<T> Default for SlidingMin<T> {
    fn default() -> Self {
        SlidingMin {
            readings: std::collections::VecDeque::new(),
        }
    }
}

impl<T: Ord + Copy> SlidingMin<T> {
    /// Take the reading of `now`; the lowest of the window.
    pub fn update(&mut self, raw: T, now: std::time::Instant) -> T {
        while self.readings.back().is_some_and(|&(_, b)| b >= raw) {
            self.readings.pop_back();
        }
        self.readings.push_back((now, raw));
        while self
            .readings
            .front()
            .is_some_and(|&(t, _)| now.saturating_duration_since(t) > BUDGET_WINDOW)
        {
            self.readings.pop_front();
        }
        // (the reading just pushed is always there)
        self.readings.front().map_or(raw, |&(_, b)| b)
    }
}

/// The lowest budget of the last [`BUDGET_WINDOW`] (module).
pub type BudgetFloor = SlidingMin<u64>;

/// One complete sample of the sampling thread: the budget given out, the
/// usage, and the tightest headroom (budget less usage, negative past the
/// budget) of the last [`BUDGET_WINDOW`], for the crash report only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sample {
    budget: u64,
    usage: u64,
    shared_budget: u64,
    headroom: i64,
    /// the driver's own figures, for the crash report only
    reading: Reading,
    /// when the driver query that gave it began: what was made before
    /// counts in its usage
    began: std::time::Instant,
    /// wgpu's bytes allocated as that query ran ([`baseline`]), for frame
    /// generation's gate; None where not read (builds without DLSS)
    allocated: Option<u64>,
    /// as [`VideoMemory::passing`]
    passing: u64,
}

impl Sample {
    /// Bytes free of this `budget`, for who needs them for long: what goes
    /// back in a moment ([`VideoMemory::passing`]) counts as free.
    fn lasting(&self, budget: u64) -> i64 {
        budget as i64 - self.usage.saturating_sub(self.passing) as i64
    }

    /// The budget the driver reported at that reading, not the lowest of the
    /// last [`BUDGET_WINDOW`] (`gate_budget`, with `forced`).
    fn reported(&self, forced: Option<u64>) -> u64 {
        let (budget, _, shared_budget, _) = self.reading.heaps;
        gate_budget(forced, budget.saturating_add(shared_budget))
    }

    /// Bytes free of it, negative past it.
    fn free_reported(&self, forced: Option<u64>) -> i64 {
        self.reported(forced) as i64 - self.usage as i64
    }
}

/// wgpu's bytes allocated as a driver query ran, from those read just
/// before it (`before`) and just after (`after`): the lesser, so what was
/// freed while it ran lowers the baseline, and what was made counts in
/// the usage and since (twice, never not at all). Only a release and an
/// allocation both inside one query escape it. None without both.
#[cfg_attr(
    not(any(test, all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64"))))),
    allow(dead_code, reason = "builds with DLSS only")
)]
fn baseline(before: Option<u64>, after: Option<u64>) -> Option<u64> {
    before.zip(after).map(|(b, a)| b.min(a))
}

/// What holds the most of what wgpu's allocator gave out, and of what we ask
/// the driver for ourselves (the texture pages in memory of their own, the
/// blocks of the geometry): MB by label (those that only a number tells apart
/// together), the largest first, then all the others. For the `memory largest`
/// line of the profile, off the frame: it copies the list of every texture and
/// buffer. None where wgpu has no such list.
pub fn largest(device: &wgpu::Device, most: usize) -> Option<String> {
    let report = device.generate_allocator_report()?;
    let ours = [
        ("texture pages", crate::dedicated::bytes()),
        ("geometry blocks", crate::geometry_memory::bytes()),
    ];
    let held = report.allocations.iter().map(|a| (a.name.as_str(), a.size));
    Some(largest_of(held.chain(ours.into_iter().filter(|&(_, bytes)| bytes > 0)), most))
}

fn largest_of<'a>(held: impl Iterator<Item = (&'a str, u64)>, most: usize) -> String {
    let mut by = std::collections::HashMap::<&str, (u64, u32)>::new();
    for (name, bytes) in held {
        let part = by
            .entry(name.trim_end_matches(|c: char| c.is_ascii_digit() || c == ' '))
            .or_default();
        *part = (part.0 + bytes, part.1 + 1);
    }
    let mut parts: Vec<_> = by.into_iter().collect();
    parts.sort_unstable_by_key(|&(name, (bytes, _))| (std::cmp::Reverse(bytes), name));
    let mb = |bytes: u64| bytes as f64 / f64::from(1 << 20);
    let (first, others) = parts.split_at(most.min(parts.len()));
    let mut out: Vec<String> = first
        .iter()
        .map(|(name, (bytes, n))| format!("{name}={:.1} ({n})", mb(*bytes)))
        .collect();
    out.push(format!("others={:.1}", mb(others.iter().map(|(_, (bytes, _))| bytes).sum())));
    out.join(", ")
}

/// The bytes of textures and buffers the process holds now: wgpu's
/// counters (a few atomics, no lock; every buffer counts, those in system
/// memory too, a few hundred MB at most), and the texture pages in memory
/// of their own and the blocks of the geometry, which are not in them.
pub fn allocated(device: &wgpu::Device) -> u64 {
    let live = device.get_internal_counters().hal;
    let ours = crate::dedicated::bytes() + crate::geometry_memory::bytes();
    (live.texture_memory.read() + live.buffer_memory.read()).max(0) as u64 + ours
}

/// Read-only access to the sampler's last result, without the device or
/// ownership of its thread. No driver query on the render thread.
#[derive(Clone)]
pub(crate) struct AheadBudget {
    latest: Arc<parking_lot::Mutex<Option<Sample>>>,
    local: u64,
}

#[derive(Clone, Copy)]
pub(crate) struct AheadRoom {
    /// What can still be spent after the usual growth margin.
    pub allowance: u64,
    /// The immediate headroom, before the growth margin.
    pub free: u64,
    /// The last tenth of the budget, where the texture streamer guards memory.
    pub tight: bool,
    /// Effective budget, including the low watermark and any test limit.
    pub budget: u64,
    /// Whether an existing pair can finish its wait at a stable budget.
    pub can_wait: bool,
}

impl AheadBudget {
    pub(crate) fn read(&self, device: &wgpu::Device, now: std::time::Instant, bytes: u64) -> Option<AheadRoom> {
        let sample = (*self.latest.lock())?;
        sample.ahead_room(now, allocated(device), forced_budget(), self.local, bytes)
    }
}

impl Sample {
    fn ahead_room(&self, now: std::time::Instant, live: u64, forced: Option<u64>, local: u64, bytes: u64) -> Option<AheadRoom> {
        if now.saturating_duration_since(self.began) > PROBE_INTERVAL * 2 {
            return None;
        }
        let budget = gate_budget(forced, self.budget);
        // Both totals include the textures and the mesh arena. Count what
        // grew since the sample without adding the whole scene twice.
        let growth = self.allocated.map_or(0, |baseline| live.saturating_sub(baseline));
        let used = self.usage.saturating_add(growth).max(live);
        Some(AheadRoom {
            allowance: crate::gpu_alloc::ahead_allowance(budget, used),
            free: budget.saturating_sub(used),
            tight: used >= budget - budget / 10,
            budget,
            // The changing estimate can fall below the bytes already in
            // use. Never start an allocation on that basis. A pair we
            // already have may finish a short wait if the rest stays
            // within a tenth of the budget and the last tenth of the
            // local heap is still free. Always respect an explicit cap.
            can_wait: forced.is_none() && used < local - local / 10 && used.saturating_sub(bytes) <= budget.saturating_add(budget / 10),
        })
    }
}

/// The driver can block even a physical-device memory query (#1992: the
/// main thread in NVIDIA's driver, the render thread idle). Keep that call
/// off every frame/UI path; readers only copy the last complete sample.
pub struct VideoMemoryProbe {
    sampler: BudgetSampler,
    /// An integrated GPU, read by its heaps ([`heap_roles`]). Never on
    /// macOS: Metal gives one figure.
    integrated: bool,
    /// For the card's identity, read once on demand (`card`).
    #[cfg(not(target_os = "macos"))]
    adapter: wgpu::Adapter,
    /// The device whose bytes allocated the sampling thread reads around
    /// its queries ([`baseline`]), under this lock and never taken out:
    /// emptied as the probe goes, before the thread stops, so a thread left
    /// to a stuck driver keeps no device alive, and the device is never
    /// dropped on it.
    #[cfg(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64"))))]
    device: Arc<parking_lot::Mutex<Option<wgpu::Device>>>,
}

#[cfg(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64"))))]
impl Drop for VideoMemoryProbe {
    fn drop(&mut self) {
        drop(self.device.lock().take());
    }
}

const PROBE_INTERVAL: Duration = Duration::from_millis(250);

/// How long the end of the sampler waits for a query under way before
/// leaving it to the driver (a stuck driver never holds up the shutdown).
const QUERY_GRACE: Duration = Duration::from_millis(50);
/// How long it waits, at most, for the thread to let its adapter go.
const RELEASE_WAIT: Duration = Duration::from_secs(2);

/// Where the sampling thread is, for its end ([`BudgetSampler`]'s `Drop`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Between two queries, waiting on the condition variable.
    Idle,
    /// In the driver's query.
    Querying,
    /// Stopped while in the query: the thread forgets its adapter instead of
    /// dropping it when the query returns.
    Abandoned,
    /// Out of its loop, dropping what it holds (the adapter).
    Releasing,
    /// Gone: nothing of the GPU is held by it any more.
    Done,
}

#[derive(Debug)]
struct Control {
    stop: bool,
    phase: Phase,
}

/// The query runs without the cache lock. A stuck driver leaves the last
/// budget available and cannot hold up a frame or the viewer's shutdown.
///
/// Its end waits for the thread to drop its copy of the adapter (#3963): left
/// to itself, the thread woke up during the process's exit holding the last
/// reference to the wgpu instance, and `vkDestroyInstance` unloaded the
/// driver's library while `exit` was running that library's finalizers (a
/// crash in `__cxa_finalize`, NVIDIA on Linux). A thread stuck in the driver
/// is not waited for; it never drops its adapter afterwards either.
struct BudgetSampler {
    latest: Arc<parking_lot::Mutex<Option<Sample>>>,
    control: Arc<(parking_lot::Mutex<Control>, parking_lot::Condvar)>,
}

impl BudgetSampler {
    #[cfg(any(test, target_os = "macos"))]
    fn new(mut query: impl FnMut() -> Option<(u64, u64, u64, u64)> + Send + 'static, interval: Duration) -> Self {
        Self::start(move || query().map(|reading| (reading, None)), interval)
    }

    /// The sampling thread, `query` giving the driver's reading and wgpu's
    /// bytes allocated as it ran ([`baseline`]), when read.
    #[allow(clippy::type_complexity, reason = "the reading and its baseline, read in one place")]
    fn start<R: Into<Reading>>(mut query: impl FnMut() -> Option<(R, Option<u64>)> + Send + 'static, interval: Duration) -> Self {
        let latest = Arc::new(parking_lot::Mutex::new(None));
        let control = Arc::new((
            parking_lot::Mutex::new(Control {
                stop: false,
                phase: Phase::Idle,
            }),
            parking_lot::Condvar::new(),
        ));
        let (output, shared) = (latest.clone(), control.clone());
        let spawned = std::thread::Builder::new().name("aurora-vram".into()).spawn(move || {
            let (lock, wake) = &*shared;
            let mut floor = BudgetFloor::default();
            let mut shared_floor = BudgetFloor::default();
            let mut tightest = SlidingMin::<i64>::default();
            let mut logged = None::<u64>;
            loop {
                {
                    let mut c = lock.lock();
                    if c.stop {
                        break;
                    }
                    c.phase = Phase::Querying;
                }
                let began = std::time::Instant::now();
                let passing = crate::geometry_memory::passing();
                let reading = query();
                // (the lesser, as for `baseline`: the usage has it for sure)
                let passing = passing.min(crate::geometry_memory::passing());
                {
                    let mut c = lock.lock();
                    if c.phase == Phase::Abandoned {
                        break;
                    }
                    c.phase = Phase::Idle;
                    // (an end waiting on the query goes on at once)
                    wake.notify_all();
                }
                if let Some((reading, allocated)) = reading {
                    let reading: Reading = reading.into();
                    let (dedicated_budget, dedicated_usage, shared_budget, shared_usage) = reading.heaps;
                    let now = std::time::Instant::now();
                    let raw = dedicated_budget.saturating_add(shared_budget);
                    let usage = dedicated_usage.saturating_add(shared_usage);
                    let budget = floor.update(raw, now);
                    let shared_budget = if shared_budget > 0 {
                        shared_floor.update(shared_budget, now)
                    } else {
                        // A missing heap budget must not pin a later reading
                        // to zero for the full conservative-budget window.
                        shared_floor = BudgetFloor::default();
                        0
                    };
                    // (the headroom follows the figure the viewer is given,
                    // forced or not: the figure of the report's other rows;
                    // noted for the report, nothing reads it otherwise)
                    let given = forced_budget().unwrap_or(raw);
                    let headroom = tightest.update(given as i64 - usage as i64, now);
                    *output.lock() = Some(Sample {
                        budget,
                        usage,
                        shared_budget,
                        headroom,
                        reading,
                        began,
                        allocated,
                        passing,
                    });
                    if logged.is_none_or(|last| budget.abs_diff(last) >= BUDGET_LOG_STEP) {
                        logged = Some(budget);
                        log::info!(
                            "GPU memory budget: {} MB given out ({} MB shared), the lowest of the last {} s ({} MB reported now, {} MB used, {SOURCE})",
                            budget >> 20,
                            shared_budget >> 20,
                            BUDGET_WINDOW.as_secs(),
                            raw >> 20,
                            usage >> 20
                        );
                    }
                }
                let mut c = lock.lock();
                if !c.stop {
                    wake.wait_for(&mut c, interval);
                }
            }
            let mut c = lock.lock();
            if c.phase == Phase::Abandoned {
                // the end of the sampler has not waited: the process may be
                // exiting, and the adapter may hold the last reference to
                // the instance; never destroy it from here
                drop(c);
                std::mem::forget(query);
                return;
            }
            c.phase = Phase::Releasing;
            drop(c);
            drop(query);
            lock.lock().phase = Phase::Done;
            wake.notify_all();
        });
        if let Err(e) = spawned {
            log::warn!("GPU memory budget: sampling thread not started ({e}); texture memory follows its setting only");
            control.0.lock().phase = Phase::Done;
        }
        Self { latest, control }
    }

    #[cfg(test)]
    fn read(&self) -> Option<(u64, u64, u64)> {
        self.sample().map(|s| (s.budget, s.usage, s.shared_budget))
    }

    fn sample(&self) -> Option<Sample> {
        *self.latest.lock()
    }

    fn headroom(&self) -> Option<i64> {
        self.latest.lock().map(|s| s.headroom)
    }

    fn reading(&self) -> Option<Reading> {
        self.latest.lock().map(|s| s.reading)
    }
}

impl Drop for BudgetSampler {
    /// Stops the thread and waits for it to let the adapter go: a query
    /// under way gets [`QUERY_GRACE`], then is left to the driver
    /// (`Abandoned`); the release itself gets [`RELEASE_WAIT`] at most.
    fn drop(&mut self) {
        let (lock, wake) = &*self.control;
        let mut c = lock.lock();
        c.stop = true;
        wake.notify_all();
        let start = std::time::Instant::now();
        while c.phase != Phase::Done {
            let waited = start.elapsed();
            if c.phase == Phase::Querying && waited >= QUERY_GRACE {
                c.phase = Phase::Abandoned;
                log::warn!("GPU memory budget: the driver's query did not return; the sampling thread is left to it");
                return;
            }
            if waited >= RELEASE_WAIT {
                log::warn!("GPU memory budget: the sampling thread did not end within {RELEASE_WAIT:?}");
                return;
            }
            let limit = if c.phase == Phase::Querying { QUERY_GRACE } else { RELEASE_WAIT };
            wake.wait_for(&mut c, limit.saturating_sub(waited));
        }
    }
}

/// A change of the budget given out worth a log line.
const BUDGET_LOG_STEP: u64 = 256 << 20;

/// Where the figures come from, for the log.
#[cfg(not(target_os = "macos"))]
const SOURCE: &str = "VK_EXT_memory_budget";
#[cfg(target_os = "macos")]
const SOURCE: &str = "MTLDevice working set";

/// Whether the driver lists VK_EXT_memory_budget.
#[cfg(not(target_os = "macos"))]
fn lists_memory_budget(extensions: &[vk::ExtensionProperties]) -> bool {
    extensions
        .iter()
        .any(|e| e.extension_name_as_c_str() == Ok(ash::ext::memory_budget::NAME))
}

/// Whether a reading can be used: a driver that fills nothing in reports no
/// budget, and a figure wrapped below zero (mesa#15725 read
/// 18446744073709367296 on a 256 MB heap, not the one read here on a
/// discrete GPU) would be past any budget, which pauses a window behind and
/// takes its textures, or a budget without a limit.
fn plausible(budget: u64, usage: u64) -> bool {
    budget > 0 && budget.max(usage) <= i64::MAX as u64
}

impl VideoMemoryProbe {
    pub(crate) fn ahead_budget(&self, local_mb: u64) -> AheadBudget {
        AheadBudget {
            latest: self.sampler.latest.clone(),
            local: local_mb.saturating_mul(1 << 20),
        }
    }

    #[cfg_attr(
        not(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64")))),
        allow(unused_variables, reason = "frame generation's baseline: builds with DLSS only")
    )]
    pub fn new(adapter: wgpu::Adapter, device: &wgpu::Device) -> Self {
        let integrated = cfg!(not(target_os = "macos")) && adapter.get_info().device_type == wgpu::DeviceType::IntegratedGpu;
        #[cfg(not(target_os = "macos"))]
        let card = adapter.clone();
        #[cfg(not(target_os = "macos"))]
        let roles = std::sync::OnceLock::new();
        #[cfg(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64"))))]
        let device = Arc::new(parking_lot::Mutex::new(Some(device.clone())));
        #[cfg(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64"))))]
        let held = device.clone();
        #[cfg(not(target_os = "macos"))]
        let sampler = BudgetSampler::start(
            move || {
                let roles = *roles.get_or_init(|| Self::budget_heaps(&adapter, integrated));
                let roles = roles?;
                // (wgpu's bytes around the query, for frame generation's
                // gate: read under the lock, the device never taken out)
                #[cfg(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64"))))]
                let before = held.lock().as_ref().map(allocated);
                let reading = Self::query(&adapter, roles)?;
                #[cfg(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64"))))]
                let allocated = baseline(before, held.lock().as_ref().map(allocated));
                #[cfg(not(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64")))))]
                let allocated = None;
                Some((reading, allocated))
            },
            PROBE_INTERVAL,
        );
        #[cfg(target_os = "macos")]
        let sampler = BudgetSampler::new(move || Self::query(&adapter), PROBE_INTERVAL);
        VideoMemoryProbe {
            sampler,
            integrated,
            #[cfg(not(target_os = "macos"))]
            adapter: card,
            #[cfg(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64"))))]
            device,
        }
    }

    /// The most recent complete sample, at most one driver query per
    /// quarter second. A blocked query keeps the previous conservative
    /// budget; None until the first reading or when none is available.
    pub fn read(&self, device: &wgpu::Device) -> Option<VideoMemory> {
        let sample = self.sampler.sample()?;
        Some(VideoMemory {
            budget: forced_budget().unwrap_or(sample.budget),
            usage: sample.usage,
            allocated: allocated(device),
            shared_budget: sample.shared_budget,
            passing: sample.passing,
        })
    }

    /// The video memory free in that sample, in bytes, negative past the
    /// budget (`gate_budget`), and when its driver query began. No driver
    /// call.
    pub fn free(&self) -> Option<(i64, std::time::Instant)> {
        let sample = self.sampler.sample()?;
        let budget = gate_budget(forced_budget(), sample.budget);
        Some((budget as i64 - sample.usage as i64, sample.began))
    }

    /// As [`free`](Self::free), for who needs the memory for long: what goes
    /// back in a moment counts as free. No driver call.
    pub fn free_lasting(&self) -> Option<i64> {
        let sample = self.sampler.sample()?;
        Some(sample.lasting(gate_budget(forced_budget(), sample.budget)))
    }

    /// As [`free_lasting`](Self::free_lasting), of the budget the driver
    /// reports now, not the lowest of the last [`BUDGET_WINDOW`]: for who
    /// waits for memory that comes back. No driver call.
    pub fn free_now(&self) -> Option<i64> {
        let sample = self.sampler.sample()?;
        Some(sample.lasting(sample.reported(forced_budget())))
    }

    /// As [`free`](Self::free), of the budget the driver reports now, not the
    /// lowest of the last [`BUDGET_WINDOW`]: what another program gives back
    /// counts at once. For who tries the memory itself before it counts on it
    /// (rt_aside.rs): the budget may rise for a moment only. No driver call.
    pub fn free_reported(&self) -> Option<(i64, std::time::Instant)> {
        let sample = self.sampler.sample()?;
        Some((sample.free_reported(forced_budget()), sample.began))
    }

    /// Frame generation's gate's reading (dlss.rs `fg_memory`): the budget
    /// (`gate_budget`), the usage, when the driver query of the sample
    /// began and wgpu's bytes allocated as it ran (None without them: a
    /// build without DLSS). No driver call.
    pub fn fg_reading(&self) -> Option<(u64, u64, std::time::Instant, u64)> {
        let sample = self.sampler.sample()?;
        let budget = gate_budget(forced_budget(), sample.budget);
        Some((budget, sample.usage, sample.began, sample.allocated?))
    }

    /// The tightest headroom of the last [`BUDGET_WINDOW`], in bytes: the
    /// budget given to the viewer less what the driver counted for it at
    /// the same reading, negative while the viewer was past the budget
    /// (the crash report's "Video memory headroom" row, #2072). None until
    /// the first reading. Read by the crash state only.
    pub fn tightest_headroom(&self) -> Option<i64> {
        self.sampler.headroom()
    }

    /// The memories of an integrated GPU apart, as last read: the driver's
    /// own figures, not the lowest budget of the last minute nor
    /// AURORA_VRAM_BUDGET_MB. None on a discrete card and on macOS. Read by
    /// the crash state only. No driver call.
    pub fn split(&self) -> Option<SplitMemory> {
        SplitMemory::of(self.integrated, self.sampler.reading()?)
    }

    /// The card's identity for the system's adapter-wide counters (the LUID
    /// Windows names its adapters by, `high << 32 | low`), the size of its
    /// largest device-local heap, and whether that heap is the card's own
    /// memory (a discrete GPU: on an integrated one it is system RAM, often
    /// full by design, and no size to measure the card's load against); None
    /// without the Vulkan 1.1 query.
    #[cfg(not(target_os = "macos"))]
    pub fn card(&self) -> Option<(u64, u64, bool)> {
        // SAFETY: the hal adapter is only borrowed for this call; the queries
        // read properties and change no state.
        let hal = unsafe { self.adapter.as_hal::<wgpu::hal::api::Vulkan>() }?;
        let shared = hal.shared_instance();
        if shared.instance_api_version() < vk::API_VERSION_1_1 {
            return None;
        }
        let mut id = vk::PhysicalDeviceIDProperties::default();
        let mut props = vk::PhysicalDeviceProperties2::default().push_next(&mut id);
        // SAFETY: as above.
        unsafe {
            shared
                .raw_instance()
                .get_physical_device_properties2(hal.raw_physical_device(), &mut props);
        }
        let dedicated = props.properties.device_type == vk::PhysicalDeviceType::DISCRETE_GPU;
        if id.device_luid_valid != vk::TRUE {
            return None;
        }
        // SAFETY: as above.
        let memory = unsafe {
            shared
                .raw_instance()
                .get_physical_device_memory_properties(hal.raw_physical_device())
        };
        // (the heaps budget_heaps picks, without its memory_budget condition:
        // only the size is read here, never the blocking budget query)
        let total = memory
            .memory_heaps_as_slice()
            .iter()
            .filter(|h| h.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL))
            .map(|h| h.size)
            .max()?;
        Some((u64::from_le_bytes(id.device_luid), total, dedicated))
    }

    /// Metal has no adapter-wide counters to name.
    #[cfg(target_os = "macos")]
    pub fn card(&self) -> Option<(u64, u64, bool)> {
        None
    }

    /// The largest device-local heap and, on an integrated GPU, the largest
    /// separate host-visible system heap, when the extension and the query
    /// it extends are there.
    #[cfg(not(target_os = "macos"))]
    fn budget_heaps(adapter: &wgpu::Adapter, integrated: bool) -> Option<HeapRoles> {
        // SAFETY: the hal adapter is only borrowed for this call; the
        // queries below read properties and change no state.
        let hal = unsafe { adapter.as_hal::<wgpu::hal::api::Vulkan>() }?;
        let shared = hal.shared_instance();
        // get_physical_device_memory_properties2 is core since Vulkan 1.1
        if shared.instance_api_version() < vk::API_VERSION_1_1 {
            return None;
        }
        // (the driver's list, not wgpu's, see the module)
        // SAFETY: as above.
        let extensions = unsafe {
            shared
                .raw_instance()
                .enumerate_device_extension_properties(hal.raw_physical_device())
        };
        if !extensions.is_ok_and(|list| lists_memory_budget(&list)) {
            return None;
        }
        // SAFETY: as above.
        let props = unsafe {
            shared
                .raw_instance()
                .get_physical_device_memory_properties(hal.raw_physical_device())
        };
        let roles = heap_roles(&props, integrated);
        (roles.dedicated.is_some() || roles.shared.is_some()).then_some(roles)
    }

    /// The driver's figures for the heaps now, by their roles.
    #[cfg(not(target_os = "macos"))]
    fn query(adapter: &wgpu::Adapter, roles: HeapRoles) -> Option<Reading> {
        // SAFETY: the hal adapter is only borrowed for this call; a physical
        // device query, valid from any thread, with the budget structure the
        // extension checked in `budget_heaps` defines.
        let hal = unsafe { adapter.as_hal::<wgpu::hal::api::Vulkan>() }?;
        let mut budget = vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
        let mut props = vk::PhysicalDeviceMemoryProperties2::default().push_next(&mut budget);
        // SAFETY: as above.
        unsafe {
            hal.shared_instance()
                .raw_instance()
                .get_physical_device_memory_properties2(hal.raw_physical_device(), &mut props);
        }
        let heap_count = props.memory_properties.memory_heap_count as usize;
        reading(&budget, heap_count, roles)
    }

    /// (budget, usage) on Metal: the working set the system recommends for
    /// this device before performance suffers, and what this process's
    /// device has allocated. The Legacy Viewer reads a fixed figure once
    /// (`kCGLRPVideoMemoryMegabytes`, indra/llwindow/llopenglview-objc.mm);
    /// both are read again here, as on Vulkan.
    #[cfg(target_os = "macos")]
    fn query(adapter: &wgpu::Adapter) -> Option<(u64, u64, u64, u64)> {
        use objc2_metal::MTLDevice;
        // SAFETY: the hal adapter is only borrowed for this call; MTLDevice
        // is thread-safe and these two properties change no state.
        let hal = unsafe { adapter.as_hal::<wgpu::hal::api::Metal>() }?;
        let device = hal.raw_device();
        let budget = device.recommendedMaxWorkingSetSize();
        (budget > 0).then_some((budget, device.currentAllocatedSize() as u64, 0, 0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    const MB: u64 = 1 << 20;

    #[test]
    fn the_largest_allocations_are_added_up_by_label() {
        let held = [
            ("shadow 0", 3 * MB),
            ("arena", 5 * MB),
            ("shadow 1", 4 * MB),
            ("tiny", MB / 2),
            ("small 3", MB),
        ];
        assert_eq!(largest_of(held.into_iter(), 2), "shadow=7.0 (2), arena=5.0 (1), others=1.5");
        assert_eq!(largest_of(held.into_iter().take(1), 2), "shadow=3.0 (1), others=0.0");
        assert_eq!(largest_of([].into_iter(), 2), "others=0.0");
    }

    #[test]
    fn reserving_images_needs_a_recent_budget_and_room_beyond_the_growth_margin() {
        let began = Instant::now();
        let sample = Sample {
            budget: 1600 * MB,
            usage: 800 * MB,
            shared_budget: 0,
            headroom: 0,
            reading: (1700 * MB, 800 * MB, 0, 0).into(),
            began,
            allocated: None,
            passing: 120 * MB,
        };
        // The driver and the live counters both include what is on its
        // way back. Whoever saw the larger total has the last word.
        let room = |mib, forced| sample.ahead_room(began, mib * MB, forced, 2000 * MB, 60 * MB).unwrap();
        assert_eq!(room(600, None).allowance, 288 * MB);
        assert_eq!(room(1000, None).allowance, 88 * MB);
        assert_eq!(room(1000, Some(2500 * MB)).allowance, 88 * MB);
        assert_eq!(room(1000, Some(1500 * MB)).allowance, 0);
        assert!(!room(1439, None).tight);
        assert!(room(1440, None).tight);
        assert_eq!(room(1800, None).allowance, 0);
        assert_eq!(room(1800, None).free, 0);
        assert_eq!(room(1550, None).free, 50 * MB);
        assert_eq!(room(1550, Some(1510 * MB)).budget, 1510 * MB);
        assert!(!room(1550, Some(1510 * MB)).can_wait);
        assert!(room(1799, None).can_wait);
        assert_eq!(room(1799, None).allowance, 0);
        assert!(!room(1800, None).can_wait);
        assert!(!sample.ahead_room(began, 1500 * MB, None, 0, 60 * MB).unwrap().can_wait);
        let larger = |mib| sample.ahead_room(began, mib * MB, None, 3000 * MB, 60 * MB).unwrap();
        assert!(larger(1820).can_wait);
        assert!(!larger(1821).can_wait);
        let tracked = Sample {
            allocated: Some(700 * MB),
            ..sample
        };
        assert_eq!(
            tracked.ahead_room(began, 900 * MB, None, 2000 * MB, 60 * MB).unwrap().allowance,
            88 * MB
        );
        assert_eq!(
            tracked.ahead_room(began, 600 * MB, None, 2000 * MB, 60 * MB).unwrap().allowance,
            288 * MB
        );
        assert!(sample.ahead_room(began + PROBE_INTERVAL * 2, 0, None, 2000 * MB, 60 * MB).is_some());
        assert!(sample.ahead_room(began + PROBE_INTERVAL * 3, 0, None, 2000 * MB, 60 * MB).is_none());
    }

    #[test]
    fn what_goes_back_in_a_moment_is_free_for_who_stays() {
        let sample = |usage: u64, passing: u64| Sample {
            budget: 8_000 * MB,
            usage: usage * MB,
            shared_budget: 0,
            headroom: 0,
            reading: (8_000 * MB, usage * MB, 0, 0).into(),
            began: Instant::now(),
            allocated: None,
            passing: passing * MB,
        };
        let free = |usage, passing, budget: u64| sample(usage, passing).lasting(budget * MB) / MB as i64;
        assert_eq!(free(5_000, 0, 8_000), 3_000);
        assert_eq!(free(5_200, 200, 8_000), 3_000, "200 MB of meshes there twice");
        assert_eq!(free(5_200, 200, 4_000), -1_000, "past the budget");
        assert_eq!(free(100, 200, 8_000), 8_000, "never more than the budget");
    }

    /// #7166: the room of a game that was closed counted a minute later.
    #[test]
    fn what_another_program_gives_back_is_reported_free_at_once() {
        // 3 GB used; the budget was 4 GB in the last minute, `now` it is more
        // or less
        let sample = |now: u64| Sample {
            budget: 4_000 * MB,
            usage: 3_000 * MB,
            shared_budget: 0,
            headroom: 0,
            reading: (now * MB, 3_000 * MB, 0, 0).into(),
            began: Instant::now(),
            allocated: None,
            passing: 0,
        };
        let free = |now, forced: Option<u64>| sample(now).free_reported(forced.map(|mb| mb * MB)) / MB as i64;
        assert_eq!(free(4_000, None), 1_000);
        assert_eq!(free(12_000, None), 9_000, "a game was closed");
        assert_eq!(free(2_500, None), -500, "past the budget");
        assert_eq!(free(12_000, Some(2_000)), -1_000, "AURORA_VRAM_BUDGET_MB");
    }

    #[test]
    fn gate_budget_takes_a_lower_override_only() {
        assert_eq!(gate_budget(None, 8_000 * MB), 8_000 * MB);
        assert_eq!(gate_budget(Some(2_000 * MB), 8_000 * MB), 2_000 * MB);
        assert_eq!(gate_budget(Some(32_000 * MB), 8_000 * MB), 8_000 * MB);
    }

    #[test]
    fn a_blocked_driver_query_cannot_block_cached_reads_or_shutdown() {
        for initial in [None, Some((8_000 * MB, 4_000 * MB, 0, 0))] {
            let (entered_tx, entered_rx) = std::sync::mpsc::channel();
            let (release_tx, release_rx) = std::sync::mpsc::channel();
            let mut first = true;
            let sampler = BudgetSampler::new(
                move || {
                    if std::mem::take(&mut first) {
                        return initial;
                    }
                    let _ = entered_tx.send(());
                    let _ = release_rx.recv();
                    Some((7_000 * MB, 3_000 * MB, 0, 0))
                },
                Duration::from_millis(1),
            );
            entered_rx
                .recv_timeout(Duration::from_secs(30))
                .expect("query entered after publishing the first sample");
            let start = Instant::now();
            let expected = initial.map(|(dedicated_budget, dedicated_usage, shared_budget, shared_usage)| {
                (
                    dedicated_budget.saturating_add(shared_budget),
                    dedicated_usage.saturating_add(shared_usage),
                    shared_budget,
                )
            });
            assert_eq!(sampler.read(), expected);
            drop(sampler);
            assert!(
                start.elapsed() < Duration::from_millis(250),
                "cache reads and shutdown waited for the blocked query"
            );
            // The query is still blocked until after both operations.
            release_tx.send(()).expect("release the sampling thread");
        }
    }

    /// #3963: once the sampler is dropped, its thread holds nothing of the
    /// GPU any more (the `Arc` stands for its copy of the adapter), so it
    /// never destroys the instance during the process's exit.
    #[test]
    fn the_end_of_the_sampler_waits_for_its_thread_to_let_go() {
        let adapter = Arc::new(());
        let held = adapter.clone();
        let sampler = BudgetSampler::new(
            move || {
                let _ = &held;
                Some((8_000 * MB, 1_000 * MB, 0, 0))
            },
            Duration::from_secs(60),
        );
        let start = Instant::now();
        while sampler.read().is_none() && start.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_millis(1));
        }
        // the thread sleeps for a minute: the end wakes it instead
        let start = Instant::now();
        drop(sampler);
        assert!(start.elapsed() < Duration::from_secs(1), "the end waited for the interval");
        assert_eq!(Arc::strong_count(&adapter), 1, "the thread still holds its adapter");
    }

    /// A query stuck in the driver is not waited for, and when it returns
    /// later the thread forgets its adapter instead of dropping it.
    #[test]
    fn a_query_left_to_the_driver_never_drops_its_adapter() {
        let adapter = Arc::new(());
        let held = adapter.clone();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let (returned_tx, returned_rx) = std::sync::mpsc::channel();
        let sampler = BudgetSampler::new(
            move || {
                let _ = &held;
                let _ = entered_tx.send(());
                let _ = release_rx.recv();
                let _ = returned_tx.send(());
                None
            },
            Duration::from_millis(1),
        );
        entered_rx.recv_timeout(Duration::from_secs(30)).expect("the query entered");
        let start = Instant::now();
        drop(sampler);
        assert!(start.elapsed() < Duration::from_millis(250), "the end waited for a stuck query");
        release_tx.send(()).expect("release the query");
        returned_rx.recv_timeout(Duration::from_secs(30)).expect("the query returned");
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(Arc::strong_count(&adapter), 2, "the abandoned thread dropped its adapter");
    }

    /// wgpu drops the extension from its own list on RADV: only the
    /// driver's list says the budget can be read there.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_budget_extension_is_found_in_the_list_of_the_driver() {
        let named = |name: &std::ffi::CStr| {
            let mut e = vk::ExtensionProperties::default();
            for (to, from) in e.extension_name.iter_mut().zip(name.to_bytes()) {
                *to = *from as std::ffi::c_char;
            }
            e
        };
        let swapchain = named(ash::khr::swapchain::NAME);
        assert!(lists_memory_budget(&[swapchain, named(ash::ext::memory_budget::NAME)]));
        assert!(!lists_memory_budget(&[swapchain]));
        assert!(!lists_memory_budget(&[]));
    }

    #[test]
    fn a_reading_without_a_budget_or_with_a_wrapped_figure_is_no_reading() {
        // the 610M under RADV, the viewer's own use just above nothing
        assert!(plausible(21_990 * MB, 0));
        // past the budget is a true reading: a window behind reacts to it
        assert!(plausible(8_000 * MB, 9_000 * MB));
        assert!(!plausible(0, 0));
        // the figure of mesa#15725, as a usage and as a budget
        assert!(!plausible(268_435_456, 18_446_744_073_709_367_296));
        assert!(!plausible(18_446_744_073_709_367_296, 0));
    }

    #[test]
    fn the_tightest_headroom_of_the_minute_is_kept_negative_included() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut h = SlidingMin::<i64>::default();
        let mb = |n: i64| n * MB as i64;
        assert_eq!(h.update(mb(9_000), at(0)), mb(9_000));
        // another program takes the card: the viewer past its budget
        assert_eq!(h.update(mb(-512), at(5)), mb(-512));
        assert_eq!(h.update(mb(2_000), at(6)), mb(-512));
        // the minute after that reading, the headroom since
        assert_eq!(h.update(mb(2_000), at(66)), mb(2_000));
    }

    /// Frame generation's baseline: the lesser of wgpu's bytes before and
    /// after the query, so a release while it ran lowers it.
    #[test]
    fn the_baseline_is_the_lesser_of_the_bytes_around_the_query() {
        // 200 MB freed while the query ran: the bytes after
        assert_eq!(baseline(Some(2_000 * MB), Some(1_800 * MB)), Some(1_800 * MB));
        // 300 MB made while it ran: the bytes before (they count since)
        assert_eq!(baseline(Some(2_000 * MB), Some(2_300 * MB)), Some(2_000 * MB));
        // the device gone at the end: no baseline, no reading for the gate
        assert_eq!(baseline(Some(2_000 * MB), None), None);
        assert_eq!(baseline(None, None), None);
    }

    /// The sampler keeps the baseline read with its query, and when that
    /// query began.
    #[test]
    fn the_sampler_keeps_the_bytes_read_around_its_query() {
        let before = Instant::now();
        let sampler = BudgetSampler::start(
            move || Some(((8_000 * MB, 1_000 * MB, 0, 0), Some(1_500 * MB))),
            Duration::from_secs(60),
        );
        let start = Instant::now();
        // (half of the wait between two readings: the first one is made at once)
        while sampler.sample().is_none() && start.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_millis(1));
        }
        let s = sampler.sample().expect("a reading");
        assert_eq!((s.budget, s.usage, s.allocated), (8_000 * MB, 1_000 * MB, Some(1_500 * MB)));
        assert!(s.began >= before && s.began <= Instant::now());
    }

    #[test]
    fn the_sampler_publishes_the_headroom_of_its_readings() {
        let readings = std::sync::Arc::new(std::sync::Mutex::new(vec![
            (7_000 * MB, 3_000 * MB, 0, 0),
            (5_000 * MB, 5_500 * MB, 0, 0),
        ]));
        let source = readings.clone();
        let sampler = BudgetSampler::new(
            move || {
                let mut r = source.lock().unwrap();
                if r.is_empty() { None } else { Some(r.remove(0)) }
            },
            Duration::from_millis(1),
        );
        let start = Instant::now();
        while sampler.read() != Some((5_000 * MB, 5_500 * MB, 0)) && start.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_millis(5));
        }
        // the budget given out is the lowest, the headroom the tightest:
        // 500 MB short at the second reading
        assert_eq!(sampler.read(), Some((5_000 * MB, 5_500 * MB, 0)));
        assert_eq!(sampler.headroom(), Some(-(500 * MB as i64)));
    }

    #[test]
    fn the_integrated_budget_sample_sums_distinct_heaps_and_retains_the_shared_cap() {
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let mut first = true;
        let sampler = BudgetSampler::new(
            move || {
                if std::mem::take(&mut first) {
                    return Some((512 * MB, 256 * MB, 7800 * MB, 700 * MB));
                }
                let _ = entered_tx.send(());
                let _ = release_rx.recv();
                Some((512 * MB, 256 * MB, 7800 * MB, 700 * MB))
            },
            Duration::from_millis(1),
        );
        entered_rx
            .recv_timeout(Duration::from_secs(30))
            .expect("second query entered after publishing the first sample");
        assert_eq!(sampler.read(), Some((8312 * MB, 956 * MB, 7800 * MB)));
        drop(sampler);
        release_tx.send(()).expect("release the sampling thread");
    }

    /// #6984: the sums read 956 of 8312 MB while the memory set aside for
    /// the GPU is full.
    #[test]
    fn the_two_memories_of_an_integrated_gpu_are_kept_apart() {
        let full = (512 * MB, 520 * MB, 7800 * MB, 436 * MB);
        assert_eq!(
            SplitMemory::of(true, full.into()),
            Some(SplitMemory {
                dedicated: Some((520 * MB, 512 * MB)),
                shared: Some((436 * MB, 7800 * MB)),
                left_out: None,
            })
        );
        // one heap for both: nothing set aside for the GPU
        assert_eq!(
            SplitMemory::of(true, (0, 0, 7800 * MB, 436 * MB).into()),
            Some(SplitMemory {
                dedicated: None,
                shared: Some((436 * MB, 7800 * MB)),
                left_out: None,
            })
        );
        // the shared heap's figures not usable: the full one still shows
        assert_eq!(
            SplitMemory::of(true, (512 * MB, 520 * MB, 0, 0).into()),
            Some(SplitMemory {
                dedicated: Some((520 * MB, 512 * MB)),
                shared: None,
                left_out: None,
            })
        );
        // a discrete card
        assert_eq!(SplitMemory::of(false, (8000 * MB, 4000 * MB, 0, 0).into()), None);

        // the sampler gives the last reading, not the lowest budget
        let readings = std::sync::Mutex::new(vec![(512 * MB, 100 * MB, 7000 * MB, 200 * MB), full]);
        let sampler = BudgetSampler::new(
            move || {
                let mut r = readings.lock().unwrap();
                if r.is_empty() { None } else { Some(r.remove(0)) }
            },
            Duration::from_millis(1),
        );
        let start = Instant::now();
        while sampler.reading() != Some(full.into()) && start.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(sampler.reading(), Some(full.into()));
        assert_eq!(sampler.read(), Some((7512 * MB, 956 * MB, 7000 * MB)));
    }

    /// The memories of a GPU: each heap's size and whether it is the
    /// card's, and each type's heap and flags, as the drivers list them.
    #[cfg(not(target_os = "macos"))]
    fn listed_memory(heaps: &[(u64, bool)], types: &[(u32, vk::MemoryPropertyFlags)]) -> vk::PhysicalDeviceMemoryProperties {
        let mut memory = vk::PhysicalDeviceMemoryProperties {
            memory_heap_count: heaps.len() as u32,
            memory_type_count: types.len() as u32,
            ..Default::default()
        };
        for (slot, &(size, local)) in memory.memory_heaps.iter_mut().zip(heaps) {
            slot.size = size;
            if local {
                slot.flags = vk::MemoryHeapFlags::DEVICE_LOCAL;
            }
        }
        for (slot, &(heap_index, property_flags)) in memory.memory_types.iter_mut().zip(types) {
            *slot = vk::MemoryType {
                property_flags,
                heap_index,
            };
        }
        memory
    }

    /// The reading of a GPU with these memories, for `figures` (used,
    /// budget) of each heap.
    #[cfg(not(target_os = "macos"))]
    fn read_of(memory: &vk::PhysicalDeviceMemoryProperties, integrated: bool, figures: &[(u64, u64)]) -> Option<Reading> {
        let mut budget = vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
        for (heap, &(used, room)) in figures.iter().enumerate() {
            budget.heap_usage[heap] = used;
            budget.heap_budget[heap] = room;
        }
        reading(&budget, memory.memory_heap_count as usize, heap_roles(memory, integrated))
    }

    /// #6984: AMD's Windows driver has a third memory on many integrated
    /// GPUs, 256 MB of the card's that the CPU can write to: full while the
    /// two others have room.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_small_writable_memory_of_an_amd_integrated_gpu_is_not_lost() {
        let local = vk::MemoryPropertyFlags::DEVICE_LOCAL;
        let host = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        let cached = host | vk::MemoryPropertyFlags::HOST_CACHED;
        // Radeon Vega 8, Windows: vulkan.gpuinfo.org report 44113
        let vega = listed_memory(
            &[(4_026_531_840, true), (6_139_412_480, false), (268_435_456, true)],
            &[(0, local), (1, host), (2, local | host), (1, cached)],
        );
        assert_eq!(mappable_heap_bytes(&vega), Some(256 * MB));
        let read = read_of(
            &vega,
            true,
            &[(2_000 * MB, 3_600 * MB), (400 * MB, 5_800 * MB), (250 * MB, 243 * MB)],
        )
        .unwrap();
        assert_eq!(
            SplitMemory::of(true, read),
            Some(SplitMemory {
                dedicated: Some((2_000 * MB, 3_600 * MB)),
                shared: Some((400 * MB, 5_800 * MB)),
                left_out: Some((250 * MB, 243 * MB)),
            })
        );
        // the sum, and so the texture budget, are what they were
        assert_eq!(read.heaps, (3_600 * MB, 2_000 * MB, 5_800 * MB, 400 * MB));
        // a wrapped figure on the small memory is no figure (mesa#15725)
        let wrapped = 18_446_744_073_709_367_296;
        let read = read_of(
            &vega,
            true,
            &[(2_000 * MB, 3_600 * MB), (400 * MB, 5_800 * MB), (wrapped, 243 * MB)],
        )
        .unwrap();
        assert_eq!(read, (3_600 * MB, 2_000 * MB, 5_800 * MB, 400 * MB).into());
    }

    /// The other layout: what is set aside and what is shared added up,
    /// two thirds given as the card's and one as the PC's.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_last_third_of_a_merged_amd_memory_is_not_lost() {
        let local = vk::MemoryPropertyFlags::DEVICE_LOCAL;
        let host = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        let cached = host | vk::MemoryPropertyFlags::HOST_CACHED;
        let layouts = [
            // Radeon Graphics, Windows: vulkan.gpuinfo.org report 43612
            listed_memory(
                &[(4_249_419_776, false), (8_498_839_552, true)],
                &[(0, host), (1, local), (1, local | host), (0, cached)],
            ),
            // Radeon 610M, Linux (RADV)
            listed_memory(
                &[(11_525_124_096, false), (23_050_248_192, true)],
                &[(1, local), (0, host), (1, local | host), (0, cached)],
            ),
        ];
        for memory in layouts {
            let read = read_of(&memory, true, &[(700 * MB, 3_900 * MB), (400 * MB, 8_000 * MB)]).unwrap();
            assert_eq!(
                SplitMemory::of(true, read),
                Some(SplitMemory {
                    dedicated: None,
                    shared: Some((400 * MB, 8_000 * MB)),
                    left_out: Some((700 * MB, 3_900 * MB)),
                })
            );
            assert_eq!(read.heaps, (0, 0, 8_000 * MB, 400 * MB));
        }
    }

    /// Discrete cards have memories without a role too (the PC's, the PCI
    /// window), and their reports stay as they were; an integrated GPU
    /// whose memories all have a role gives none left out.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_discrete_card_has_no_memory_apart_and_two_heaps_leave_none_out() {
        let nvidia = discrete_memory(&[(32_600 * MB, true), (46_400 * MB, false)], Some(0));
        let read = read_of(&nvidia, false, &[(4_000 * MB, 25_000 * MB), (300 * MB, 46_400 * MB)]).unwrap();
        assert_eq!(read.heaps, (25_000 * MB, 4_000 * MB, 0, 0));
        assert_eq!(SplitMemory::of(false, read), None);
        // a discrete Radeon without Resizable BAR
        let radeon = discrete_memory(&[(16_000 * MB, true), (46_400 * MB, false), (256 * MB, true)], Some(2));
        let read = read_of(
            &radeon,
            false,
            &[(4_000 * MB, 15_000 * MB), (300 * MB, 46_400 * MB), (250 * MB, 243 * MB)],
        )
        .unwrap();
        assert_eq!(read.heaps, (15_000 * MB, 4_000 * MB, 0, 0));
        assert_eq!(SplitMemory::of(false, read), None);

        let local = vk::MemoryPropertyFlags::DEVICE_LOCAL;
        let host = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        let two = listed_memory(&[(512 * MB, true), (16_000 * MB, false)], &[(0, local), (1, host)]);
        let read = read_of(&two, true, &[(520 * MB, 512 * MB), (436 * MB, 7_800 * MB)]).unwrap();
        assert_eq!(read, (512 * MB, 520 * MB, 7_800 * MB, 436 * MB).into());
        // one memory for all: Intel
        let one = listed_memory(&[(16_000 * MB, true)], &[(0, local | host)]);
        let read = read_of(&one, true, &[(436 * MB, 7_800 * MB)]).unwrap();
        assert_eq!(read, (0, 0, 7_800 * MB, 436 * MB).into());
        // nothing filled in
        assert_eq!(read_of(&two, true, &[]), None);
    }

    /// Memory types of a discrete NVIDIA GPU: video memory alone, system
    /// memory (plain and cached), and video memory the CPU can map, on the
    /// heap `mappable_heap`.
    #[cfg(not(target_os = "macos"))]
    fn discrete_memory(heaps: &[(u64, bool)], mappable_heap: Option<u32>) -> vk::PhysicalDeviceMemoryProperties {
        let host = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        let mut memory = vk::PhysicalDeviceMemoryProperties {
            memory_heap_count: heaps.len() as u32,
            memory_type_count: 3 + u32::from(mappable_heap.is_some()),
            ..Default::default()
        };
        for (i, &(size, local)) in heaps.iter().enumerate() {
            memory.memory_heaps[i].size = size;
            if local {
                memory.memory_heaps[i].flags = vk::MemoryHeapFlags::DEVICE_LOCAL;
            }
        }
        memory.memory_types[0].heap_index = 0;
        memory.memory_types[0].property_flags = vk::MemoryPropertyFlags::DEVICE_LOCAL;
        memory.memory_types[1].heap_index = 1;
        memory.memory_types[1].property_flags = host;
        memory.memory_types[2].heap_index = 1;
        memory.memory_types[2].property_flags = host | vk::MemoryPropertyFlags::HOST_CACHED;
        if let Some(heap) = mappable_heap {
            memory.memory_types[3].heap_index = heap;
            memory.memory_types[3].property_flags = vk::MemoryPropertyFlags::DEVICE_LOCAL | host;
        }
        memory
    }

    #[test]
    fn mappable_override_takes_whole_megabytes_only() {
        assert_eq!(mappable_override(Some("246")), Some(246));
        assert_eq!(mappable_override(Some(" 246 ")), Some(246));
        assert_eq!(mappable_override(Some("0")), Some(0));
        assert_eq!(mappable_override(None), None);
        for bad in ["", "-1", "246MB", "2.5", "x"] {
            assert_eq!(mappable_override(Some(bad)), None, "{bad:?}");
        }
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn mappable_video_memory_is_the_small_heap_without_resizable_bar() {
        // Resizable BAR: the mappable type sits on the video memory itself
        let whole = discrete_memory(&[(32_600 * MB, true), (46_400 * MB, false)], Some(0));
        assert_eq!(mappable_heap_bytes(&whole), Some(32_600 * MB));
        // without it: a third heap of the size of the PCI window
        let window = discrete_memory(&[(16_000 * MB, true), (46_400 * MB, false), (246 * MB, true)], Some(2));
        assert_eq!(mappable_heap_bytes(&window), Some(246 * MB));
        // two such types: the first in index order, as the allocator takes
        // it, not the largest heap
        let mut two = window;
        two.memory_type_count = 5;
        two.memory_types[4].heap_index = 0;
        two.memory_types[4].property_flags = two.memory_types[3].property_flags;
        assert_eq!(mappable_heap_bytes(&two), Some(246 * MB));
        // host-visible but not coherent: not the type the allocator asks for
        let mut incoherent = window;
        incoherent.memory_types[3].property_flags = vk::MemoryPropertyFlags::DEVICE_LOCAL | vk::MemoryPropertyFlags::HOST_VISIBLE;
        assert_eq!(mappable_heap_bytes(&incoherent), None);
        // no mappable video memory: mapped buffers live in system memory
        let none = discrete_memory(&[(16_000 * MB, true), (46_400 * MB, false)], None);
        assert_eq!(mappable_heap_bytes(&none), None);
        // a type naming a heap the driver did not list is no reading
        let mut broken = discrete_memory(&[(16_000 * MB, true), (46_400 * MB, false)], Some(0));
        broken.memory_types[3].heap_index = 7;
        assert_eq!(mappable_heap_bytes(&broken), None);
        // an integrated GPU: one heap, all of it mappable
        let mut unified = vk::PhysicalDeviceMemoryProperties {
            memory_heap_count: 1,
            memory_type_count: 1,
            ..Default::default()
        };
        unified.memory_heaps[0].size = 16_000 * MB;
        unified.memory_heaps[0].flags = vk::MemoryHeapFlags::DEVICE_LOCAL;
        unified.memory_types[0].property_flags =
            vk::MemoryPropertyFlags::DEVICE_LOCAL | vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        assert_eq!(mappable_heap_bytes(&unified), Some(16_000 * MB));
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn integrated_heap_roles_include_shared_ram_once_and_discrete_roles_stay_local() {
        let mut split = vk::PhysicalDeviceMemoryProperties {
            memory_heap_count: 2,
            memory_type_count: 2,
            ..Default::default()
        };
        split.memory_heaps[0].size = 512 * MB;
        split.memory_heaps[0].flags = vk::MemoryHeapFlags::DEVICE_LOCAL;
        split.memory_heaps[1].size = 16_000 * MB;
        split.memory_types[0].heap_index = 0;
        split.memory_types[0].property_flags = vk::MemoryPropertyFlags::DEVICE_LOCAL;
        split.memory_types[1].heap_index = 1;
        split.memory_types[1].property_flags = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;

        assert_eq!(
            heap_roles(&split, false),
            HeapRoles {
                dedicated: Some(0),
                shared: None
            }
        );
        assert_eq!(
            heap_roles(&split, true),
            HeapRoles {
                dedicated: Some(0),
                shared: Some(1)
            }
        );

        let mut unified = vk::PhysicalDeviceMemoryProperties {
            memory_heap_count: 1,
            memory_type_count: 1,
            ..Default::default()
        };
        unified.memory_heaps[0].size = 16_000 * MB;
        unified.memory_heaps[0].flags = vk::MemoryHeapFlags::DEVICE_LOCAL;
        unified.memory_types[0].heap_index = 0;
        unified.memory_types[0].property_flags =
            vk::MemoryPropertyFlags::DEVICE_LOCAL | vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        assert_eq!(
            heap_roles(&unified, true),
            HeapRoles {
                dedicated: None,
                shared: Some(0)
            }
        );

        let mut local_shared = vk::PhysicalDeviceMemoryProperties {
            memory_heap_count: 2,
            memory_type_count: 2,
            ..Default::default()
        };
        local_shared.memory_heaps[0].size = 512 * MB;
        local_shared.memory_heaps[0].flags = vk::MemoryHeapFlags::DEVICE_LOCAL;
        local_shared.memory_heaps[1].size = 16_000 * MB;
        local_shared.memory_heaps[1].flags = vk::MemoryHeapFlags::DEVICE_LOCAL;
        local_shared.memory_types[0].heap_index = 0;
        local_shared.memory_types[0].property_flags = vk::MemoryPropertyFlags::DEVICE_LOCAL;
        local_shared.memory_types[1].heap_index = 1;
        local_shared.memory_types[1].property_flags =
            vk::MemoryPropertyFlags::DEVICE_LOCAL | vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        assert_eq!(
            heap_roles(&local_shared, true),
            HeapRoles {
                dedicated: Some(0),
                shared: Some(1)
            }
        );
    }

    #[test]
    fn a_drop_counts_at_once_and_a_rise_once_it_has_held_a_minute() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut f = BudgetFloor::default();
        assert_eq!(f.update(11_174 * MB, at(0)), 11_174 * MB);
        // a second viewer comes: at once
        assert_eq!(f.update(8_385 * MB, at(1)), 8_385 * MB);
        assert_eq!(f.update(3_835 * MB, at(2)), 3_835 * MB);
        // it leaves: the low figure holds for the window
        assert_eq!(f.update(11_174 * MB, at(3)), 3_835 * MB);
        assert_eq!(f.update(11_174 * MB, at(62)), 3_835 * MB);
        // a minute after the last low reading, the higher one
        assert_eq!(f.update(11_174 * MB, at(63)), 11_174 * MB);
    }

    #[test]
    fn a_budget_swinging_every_few_seconds_gives_out_its_low_side() {
        // the grid's figures with a second viewer open: 8.4 GB with the
        // textures loaded, 11.2 GB once they are lowered, every 5 s
        let t0 = Instant::now();
        let mut f = BudgetFloor::default();
        let mut given = Vec::new();
        for i in 0..120u64 {
            let raw = if (i / 5) % 2 == 0 { 8_385 * MB } else { 11_174 * MB };
            given.push(f.update(raw, t0 + Duration::from_secs(i)));
        }
        assert!(given.iter().all(|&b| b == 8_385 * MB), "{given:?}");
    }

    #[test]
    fn the_floor_follows_the_lowest_reading_still_in_the_window() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut f = BudgetFloor::default();
        f.update(9_000 * MB, at(0));
        f.update(7_000 * MB, at(10));
        f.update(8_000 * MB, at(20));
        assert_eq!(f.update(10_000 * MB, at(30)), 7_000 * MB);
        // 7 GB out of the window: the 8 GB of t = 20 is the lowest left
        assert_eq!(f.update(10_000 * MB, at(71)), 8_000 * MB);
        assert_eq!(f.update(10_000 * MB, at(81)), 10_000 * MB);
        // the readings kept stay few: each lower than the next
        assert!(f.readings.len() <= 2, "{:?}", f.readings);
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn apple_silicon_unified_memory_and_memoryless_attachments() {
        use objc2_metal::MTLDevice;
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let unified = unified_memory(&adapter);
        let mappable = mappable_mb_of(&adapter);
        if unified {
            assert!(mappable.is_some_and(|mb| mb > 0), "unified Mac should report mappable MB");
        }
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        // Verify transient MSAA color + depth targets validate and resolve
        // cleanly and use Metal memoryless storage on Apple Silicon.
        let transient = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TRANSIENT_ATTACHMENT;
        // SAFETY: read-only MTLDevice allocation counter query on the borrowed hal adapter.
        let before = unsafe { adapter.as_hal::<wgpu::hal::api::Metal>() }
            .map(|h| h.raw_device().currentAllocatedSize())
            .unwrap_or(0);
        let msaa = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test transient msaa"),
            size: wgpu::Extent3d {
                width: 1024,
                height: 1024,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 4,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: transient,
            view_formats: &[],
        });
        let depth = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test transient depth"),
            size: wgpu::Extent3d {
                width: 1024,
                height: 1024,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 4,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: transient,
            view_formats: &[],
        });
        // SAFETY: read-only MTLDevice allocation counter query on the borrowed hal adapter.
        let after = unsafe { adapter.as_hal::<wgpu::hal::api::Metal>() }
            .map(|h| h.raw_device().currentAllocatedSize())
            .unwrap_or(0);
        if unified {
            // 1024x1024x4x(8+4) = 48 MiB if backed by RAM; Memoryless uses 0.
            assert_eq!(after, before, "transient MSAA targets should stay memoryless");
        }
        let resolved = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test resolve target"),
            size: wgpu::Extent3d {
                width: 1024,
                height: 1024,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let msaa_view = msaa.create_view(&Default::default());
        let depth_view = depth.create_view(&Default::default());
        let resolve_view = resolved.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("test transient pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &msaa_view,
                    depth_slice: None,
                    resolve_target: Some(&resolve_view),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::GREEN),
                        store: wgpu::StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
        }
        queue.submit([encoder.finish()]);
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
    }
}
