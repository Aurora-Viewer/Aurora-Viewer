//! Video memory that comes to the geometry arena, and leaves it, by blocks:
//! its buffers stay where they are (arena/in_place.rs says which blocks).
//!
//! A buffer that is full is otherwise made again twice as large, and its
//! content copied. Both are there at once, the first use of so much fresh
//! memory holds a frame (0.1 s for 215 MB on a GTX 660, 0.4 s for 860 MB on a
//! nearly full RTX 3090), and it never shrinks. Vulkan's sparse binding gives a
//! buffer its addresses first, as many as it may ever need, then memory to any
//! part of it: 2 ms for a block, on the thread here, while the frames go on.
//! Both cards draw from it as fast as from a buffer made whole (0.3 % apart at
//! most).
//!
//! The device has to be opened with the feature, and with a queue that binds,
//! never wgpu's own. wgpu knows nothing of either: [`open_hal`] opens the
//! device as wgpu would, with both. One that the driver refuses opens without,
//! and the arena grows by copies, as it does where the backend is not Vulkan.
//!
//! Some cards want memory behind every part of a buffer before they use it (the
//! GTX 660, which has no `sparseResidencyBuffer`): a small block lies there, the
//! same one again and again, behind all that has none of its own.
//!
//! No order meets the display of a picture, which it would hold for several
//! frames (present_apart.rs).
//!
//! The buffers are there twice, over the same memory: a block that is half
//! empty changes its own behind those that no frame uses, and the frames then
//! go over to them ([`GoOver`], arena/in_place/squeeze.rs). They say so to the
//! driver where the card has a word for it (`sparseResidencyAliased`). The GTX
//! 660 has none, and needs none: what one buffer writes, another over the same
//! memory reads after a barrier, sparse or not (512 MB checked there, no byte
//! wrong).
//!
//! With NVIDIA's own driver only for now: the others are not measured.
//! `AURORA_GEOMETRY_IN_PLACE` = `1` tries it with any, `whole` too and as those
//! cards want it, `0` with none.

use crate::arena::in_place::squeeze::Squeezed;
use crate::arena::in_place::{Answer, Memory, PAGE, Part, Run, bytes_of};
use ash::vk::{self, Handle};
use std::collections::VecDeque;
use std::ffi::CStr;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use wgpu::hal::api::Vulkan;

/// The block that lies behind what has no memory of its own, on the cards that
/// want some everywhere.
const SPARE: u64 = 4 << 20;
/// The three buffers, twice, together span less than this.
const SPACE: u64 = 12 << 30;
/// How long the thread is waited for, that a driver may hold for ever.
const RELEASE_WAIT: Duration = Duration::from_secs(2);
/// An order that takes longer is logged, with the time of each call.
const SLOW: Duration = Duration::from_millis(20);

/// Bytes of video memory held here (wgpu's counters do not see them).
static BYTES: AtomicU64 = AtomicU64::new(0);
/// Those that go back in a moment: what the runs had before their squeeze.
static PASSING: AtomicU64 = AtomicU64::new(0);

pub(crate) fn bytes() -> u64 {
    BYTES.load(Ordering::Relaxed)
}

pub(crate) fn passing() -> u64 {
    PASSING.load(Ordering::Relaxed)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How a device gives memory to a buffer that is already in use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Binding {
    /// The family whose first queue does it, never wgpu's.
    family: u32,
    /// Buffers may be used while parts of them have no memory.
    partly: bool,
    /// Buffers may say that others lie over the same memory.
    aliased: bool,
}

/// What `adapter` offers for it, and is asked for.
pub(crate) fn offered(adapter: &wgpu::Adapter) -> Option<Binding> {
    let asked = std::env::var("AURORA_GEOMETRY_IN_PLACE").ok();
    let info = adapter.get_info();
    if !wanted(asked.as_deref(), info.vendor, &info.driver) {
        return None;
    }
    let mut binding = binding_of(adapter)?;
    binding.partly &= asked.as_deref() != Some("whole");
    Some(binding)
}

fn binding_of(adapter: &wgpu::Adapter) -> Option<Binding> {
    // SAFETY: the hal adapter is only read, while `adapter` lives.
    let hal = unsafe { adapter.as_hal::<Vulkan>() }?;
    let (instance, card) = (hal.shared_instance().raw_instance(), hal.raw_physical_device());
    // SAFETY: queries that change nothing, on a card of this instance.
    let (features, space, families) = unsafe {
        (
            instance.get_physical_device_features(card),
            instance.get_physical_device_properties(card).limits.sparse_address_space_size,
            instance.get_physical_device_queue_family_properties(card),
        )
    };
    choose(&features, space, &families)
}

#[cfg(test)]
impl Binding {
    pub fn for_tests() -> Self {
        Binding {
            family: 1,
            partly: true,
            aliased: true,
        }
    }

    /// As this card does it, or as one that wants memory everywhere does.
    pub fn of_this_card(adapter: &wgpu::Adapter, whole: bool) -> Option<Self> {
        let mut binding = binding_of(adapter)?;
        binding.partly &= !whole;
        Some(binding)
    }
}

/// Whether it is asked for: with the driver that was measured, or as the
/// variable says.
fn wanted(asked: Option<&str>, vendor: u32, driver: &str) -> bool {
    match asked {
        Some("0") => false,
        Some("1" | "whole") => true,
        // (Mesa's driver for the same cards calls itself NVK)
        _ => vendor == 0x10DE && driver == "NVIDIA",
    }
}

/// The queue that binds: of another family than wgpu's, the first one, and one
/// that only copies before those that others may ask for (Streamline takes some
/// that compute).
fn choose(features: &vk::PhysicalDeviceFeatures, space: u64, families: &[vk::QueueFamilyProperties]) -> Option<Binding> {
    if features.sparse_binding == vk::FALSE || space < SPACE {
        return None;
    }
    let others = vk::QueueFlags::GRAPHICS | vk::QueueFlags::COMPUTE;
    let family = (1..families.len())
        .filter(|&n| families[n].queue_count > 0 && families[n].queue_flags.contains(vk::QueueFlags::SPARSE_BINDING))
        .min_by_key(|&n| families[n].queue_flags.intersects(others))?;
    Some(Binding {
        family: family as u32,
        partly: features.sparse_residency_buffer == vk::TRUE,
        aliased: features.sparse_residency_aliased == vk::TRUE,
    })
}

/// The device last opened with a queue for it, by its handle.
static OPENED: Mutex<Option<(u64, Binding)>> = Mutex::new(None);

/// A device is being opened: whatever it is, it has no such queue until
/// [`open_hal`] says so (one that is gone may have had the same handle).
pub(crate) fn device_opening() {
    *lock(&OPENED) = None;
}

/// How this device does it, when it was opened for it.
fn of(device: &wgpu::Device) -> Option<Binding> {
    // SAFETY: only its handle is read.
    let handle = unsafe { device.as_hal::<Vulkan>() }?.raw_device().handle().as_raw();
    lock(&OPENED).filter(|&(opened, _)| opened == handle).map(|(_, binding)| binding)
}

/// What a way of opening the device adds to it, with the names of wgpu-hal's
/// `CreateDeviceCallbackArgs`, which only wgpu-hal can make.
pub(crate) struct Additions<'arg, 'pnext, 'this>
where
    'this: 'pnext,
{
    pub extensions: &'arg mut Vec<&'static CStr>,
    pub queue_create_infos: &'arg mut Vec<vk::DeviceQueueCreateInfo<'pnext>>,
    pub create_info: &'arg mut vk::DeviceCreateInfo<'pnext>,
    _this: PhantomData<&'this ()>,
}

pub(crate) type Add<'this> = dyn for<'arg, 'pnext> FnOnce(Additions<'arg, 'pnext, 'this>) + 'this;

/// wgpu-hal's device of this adapter with what `add` asks for, as its own
/// `open_with_callback` makes it; and, when there is a `binding`, with the
/// feature and the queue for it, which that one has no way to ask for: it sets
/// the features of Vulkan 1.0 after its callback, and names one queue only.
///
/// # Safety
///
/// As for wgpu-hal's: `add` removes nothing, and asks for nothing that the
/// adapter does not offer.
pub(crate) unsafe fn open_hal<'a>(
    hal: &wgpu::hal::vulkan::Adapter,
    (features, limits, hints): (wgpu::Features, &wgpu::Limits, &wgpu::MemoryHints),
    binding: Option<Binding>,
    add: Box<Add<'a>>,
) -> Result<wgpu::hal::OpenDevice<Vulkan>, String> {
    device_opening();
    let Some(binding) = binding else {
        let add: Box<wgpu::hal::vulkan::CreateDeviceCallback<'a>> = Box::new(|args| {
            add(Additions {
                extensions: args.extensions,
                queue_create_infos: args.queue_create_infos,
                create_info: args.create_info,
                _this: PhantomData,
            });
        });
        // SAFETY: the caller's word.
        return unsafe { hal.open_with_callback(features, limits, hints, Some(add)) }.map_err(|e| e.to_string());
    };
    let mut extensions = hal.required_device_extensions(features);
    let mut supported = hal.physical_device_features(&extensions, features);
    let one = |family| {
        vk::DeviceQueueCreateInfo::default()
            .queue_family_index(family)
            .queue_priorities(&[1.0])
    };
    let mut queues = vec![one(0)];
    let mut info = vk::DeviceCreateInfo::default();
    add(Additions {
        extensions: &mut extensions,
        queue_create_infos: &mut queues,
        create_info: &mut info,
        _this: PhantomData,
    });
    if queues.iter().any(|queue| queue.queue_family_index == binding.family) {
        return Err(format!("queue family {} is asked for twice", binding.family));
    }
    queues.push(one(binding.family));
    let core = supported
        .get_core()
        .sparse_binding(true)
        .sparse_residency_buffer(binding.partly)
        .sparse_residency_aliased(binding.aliased);
    let names: Vec<_> = extensions.iter().map(|name| name.as_ptr()).collect();
    let info = info.queue_create_infos(&queues).enabled_extension_names(&names);
    // (wgpu's features of Vulkan 1.0 come last, ours in their place)
    let info = supported.add_to_device_create(info).enabled_features(&core);
    let card = hal.raw_physical_device();
    // SAFETY: what wgpu-hal asks for, the caller's additions, and a feature
    // and a queue that this card offers (`offered`); all of it is alive.
    let raw = unsafe { hal.shared_instance().raw_instance().create_device(card, &info, None) }.map_err(|e| e.to_string())?;
    let handle = raw.handle().as_raw();
    // SAFETY: just made from this adapter, with these extensions, wgpu-hal's
    // features for them, and one queue at least in the family 0.
    let opened = unsafe { hal.device_from_raw(raw, None, &extensions, features, limits, hints, 0, 0) }.map_err(|e| e.to_string())?;
    *lock(&OPENED) = Some((handle, binding));
    Ok(opened)
}

/// Held by the thread here while it hands an order to its queue, and by
/// whoever waits for the whole device ([`paused`]).
static QUEUE: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

/// Around anything that waits for the whole device (`vkDeviceWaitIdle`), which
/// no queue may be used beside: wgpu does it each time it lets go of a
/// swapchain (present.rs, outside.rs, renderer.rs). However long the driver
/// takes for the order that it is given: that wait would be for this queue too.
pub(crate) fn paused() -> parking_lot::MutexGuard<'static, ()> {
    QUEUE.lock()
}

/// The most bytes that a buffer of this device may span, its memory coming by
/// blocks. None when the device was not opened for it.
pub(crate) fn most(device: &wgpu::Device) -> Option<u64> {
    if of(device)?.partly {
        return Some(u64::MAX);
    }
    // (there is memory behind all of it there: no more than could ever come)
    let memory = memory_of(device)?;
    let own = |heap: &&vk::MemoryHeap| heap.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL);
    memory.memory_heaps_as_slice().iter().filter(own).map(|heap| heap.size).max()
}

fn memory_of(device: &wgpu::Device) -> Option<vk::PhysicalDeviceMemoryProperties> {
    // SAFETY: only borrowed for the query below.
    let hal = unsafe { device.as_hal::<Vulkan>() }?;
    let instance = hal.shared_instance().raw_instance();
    // SAFETY: a query that changes nothing, valid from any thread.
    Some(unsafe { instance.get_physical_device_memory_properties(hal.raw_physical_device()) })
}

/// Some memory, and its size.
type Piece = (vk::DeviceMemory, u64);

/// The memory of a run, the same behind both sets of buffers but between a
/// squeeze and its end.
struct Behind {
    run: Run,
    /// What came with it, or with its last squeeze, and what filled its holes
    /// since.
    pieces: Vec<Piece>,
    /// What it had before the squeeze: behind the set that the frames leave.
    before: Vec<Piece>,
}

/// The buffers, their memory, and the fence that the thread waits on: whoever
/// lets go of them last destroys them.
struct Held {
    device: ash::Device,
    /// Two sets, each in the order of [`crate::arena::in_place::Stream`].
    buffers: [[vk::Buffer; 3]; 2],
    /// The block behind what has no memory of its own; null on a card that
    /// needs none there.
    spare: vk::DeviceMemory,
    fence: vk::Fence,
    open: Mutex<Vec<Behind>>,
}

impl Held {
    /// Gives this memory back to the driver; how much it was.
    ///
    /// # Safety
    ///
    /// It lies behind no buffer that is still there, and the GPU is through
    /// with it.
    unsafe fn free(&self, pieces: impl IntoIterator<Item = Piece>) -> u64 {
        let mut freed = 0;
        for (memory, bytes) in pieces {
            // SAFETY: the caller's word; made on this device.
            unsafe { self.device.free_memory(memory, None) };
            BYTES.fetch_sub(bytes, Ordering::Relaxed);
            freed += bytes;
        }
        freed
    }

    /// The same for what a run had before its squeeze.
    ///
    /// # Safety
    ///
    /// As for [`Self::free`].
    unsafe fn free_before(&self, run: &mut Behind) {
        // SAFETY: the caller's word.
        let freed = unsafe { self.free(std::mem::take(&mut run.before)) };
        PASSING.fetch_sub(freed, Ordering::Relaxed);
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let open = std::mem::take(self.open.get_mut().unwrap_or_else(PoisonError::into_inner));
        // SAFETY: the last holder is wgpu, through with the buffers (after the
        // last submission that used them), or the arena, once the thread has
        // let go of its share: both keep the device alive. Null handles are
        // allowed.
        unsafe {
            for buffer in self.buffers.into_iter().flatten() {
                self.device.destroy_buffer(buffer, None);
            }
            for mut run in open {
                self.free_before(&mut run);
                self.free(run.pieces);
            }
            if self.spare != vk::DeviceMemory::null() {
                self.free([(self.spare, SPARE)]);
            }
            self.device.destroy_fence(self.fence, None);
        }
    }
}

enum Order {
    /// Memory behind these parts of a run: all of it, or its holes.
    Give(Run, Vec<Part>),
    /// No mesh lies there any more, and the GPU is through with those that did.
    Back(Run),
    /// Memory of their size behind these runs, in the set that no frame uses.
    Squeeze(Vec<Squeezed>),
    /// The frames have gone over to that set, and the GPU is through with those
    /// before: the same in the set that they left.
    Settle,
    End,
}

/// Where the thread stands when the arena goes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum End {
    Running,
    /// It hangs in the driver: whatever it holds stays as it is.
    Abandoned,
    Over,
}

type Ending = Arc<(Mutex<End>, Condvar)>;

/// What the arena and the thread tell each other.
struct Talk {
    orders: Sender<Order>,
    answers: Receiver<Answer>,
    /// Those that wait for an answer.
    asked: Vec<Run>,
}

impl Memory for Talk {
    fn ask(&mut self, run: Run) {
        self.fill(run, run.parts().collect());
    }

    fn fill(&mut self, run: Run, holes: Vec<Part>) {
        self.asked.push(run);
        // (a thread that is gone: the next `hear` says so)
        let _ = self.orders.send(Order::Give(run, holes));
    }

    fn squeeze(&mut self, runs: Vec<Squeezed>) {
        // (one that is gone never answers: the device is lost then, and these
        // runs stay as they are)
        let _ = self.orders.send(Order::Squeeze(runs));
    }

    fn hear(&mut self, within: Duration) -> Option<Answer> {
        let answer = if within.is_zero() {
            self.answers.try_recv().map_err(|e| e == TryRecvError::Disconnected)
        } else {
            self.answers.recv_timeout(within).map_err(|e| e == RecvTimeoutError::Disconnected)
        };
        let answer = match answer {
            Ok(answer) => answer,
            Err(gone) => {
                let run = self.asked.first().copied().filter(|_| gone)?;
                Answer::Refused(run, "its thread has ended".into())
            }
        };
        if let Answer::Open(run) | Answer::Refused(run, _) = &answer {
            self.asked.retain(|asked| asked != run);
        }
        Some(answer)
    }
}

/// Gives the arena's blocks their memory, on a thread of its own.
pub(crate) struct Blocks {
    talk: Talk,
    ending: Ending,
    /// The set that no frame uses.
    other: [wgpu::Buffer; 3],
    /// (before the device, which it needs to go)
    held: Arc<Held>,
    _device: wgpu::Device,
}

impl Blocks {
    /// The buffers of these descriptors (vertices, their second stream,
    /// indices), and who gives them their memory: they have none yet. None
    /// when the device was not opened for it, or when the driver refuses.
    pub fn new(device: &wgpu::Device, descriptors: [&wgpu::BufferDescriptor<'_>; 3]) -> Option<([wgpu::Buffer; 3], Self)> {
        let binding = of(device)?;
        let (held, kind, address) = make(device, binding, descriptors)
            .inspect_err(|why| log::warn!("geometry memory: {why}: the arena grows by copies"))
            .ok()?;
        let held = Arc::new(held);
        // SAFETY: a queue that this device was opened with (`of`).
        let queue = unsafe { held.device.get_device_queue(binding.family, 0) };
        let (orders, told) = std::sync::mpsc::channel();
        let (answer, answers) = std::sync::mpsc::channel();
        let ending = Ending::new((Mutex::new(End::Running), Condvar::new()));
        let binder = Binder {
            held: Some((held.clone(), device.clone())),
            queue,
            kind,
            address,
            ending: ending.clone(),
        };
        let sizes = descriptors.map(|descriptor| descriptor.size);
        std::thread::Builder::new()
            .name("aurora-geometry".into())
            .spawn(move || binder.run(sizes, &told, &answer))
            .inspect_err(|e| log::warn!("geometry memory: its thread did not start ({e}): the arena grows by copies"))
            .ok()?;
        let [buffers, other] = held.buffers.map(|set| {
            std::array::from_fn(|n| {
                let theirs = held.clone();
                // SAFETY: the buffer lives as long as `held`, of which wgpu
                // keeps a share until it is through with it; it is never
                // mapped.
                let hal = unsafe { wgpu::hal::vulkan::Buffer::from_raw_externally_owned(set[n], Box::new(move || drop(theirs))) };
                // SAFETY: made on this device, of this size, with these usages.
                // The arena writes a range before anything reads it, and what
                // it wrote in one set the other has too (`GoOver`).
                unsafe { device.create_buffer_from_hal::<Vulkan>(hal, descriptors[n]) }
            })
        });
        let blocks = Blocks {
            talk: Talk {
                orders,
                answers,
                asked: Vec::new(),
            },
            ending,
            other,
            held,
            _device: device.clone(),
        };
        Some((buffers, blocks))
    }

    /// The runs squeezed have their memory behind the other set: from this
    /// frame on it takes the place of these `buffers`, whose `parts` that lie
    /// in those runs the frame copies first.
    pub fn go_over(&mut self, buffers: [&mut wgpu::Buffer; 3], parts: Vec<Part>) -> GoOver {
        let to = self.other.clone();
        for (ours, theirs) in self.other.iter_mut().zip(buffers) {
            std::mem::swap(ours, theirs);
        }
        GoOver {
            from: self.other.clone(),
            to,
            parts,
            held: self.held.clone(),
            orders: self.talk.orders.clone(),
        }
    }

    /// What goes with the frame that no longer uses these runs.
    pub fn leaving(&self, runs: Vec<Run>) -> Option<Leaving> {
        (!runs.is_empty()).then(|| Leaving {
            runs,
            orders: self.talk.orders.clone(),
        })
    }
}

impl Memory for Blocks {
    fn ask(&mut self, run: Run) {
        self.talk.ask(run);
    }

    fn fill(&mut self, run: Run, holes: Vec<Part>) {
        self.talk.fill(run, holes);
    }

    fn squeeze(&mut self, runs: Vec<Squeezed>) {
        self.talk.squeeze(runs);
    }

    fn hear(&mut self, within: Duration) -> Option<Answer> {
        self.talk.hear(within)
    }
}

impl Drop for Blocks {
    fn drop(&mut self) {
        let _ = self.talk.orders.send(Order::End);
        let (end, over) = &*self.ending;
        let (mut end, _) = over
            .wait_timeout_while(lock(end), RELEASE_WAIT, |end| *end == End::Running)
            .unwrap_or_else(PoisonError::into_inner);
        if *end == End::Running {
            *end = End::Abandoned;
            log::warn!("geometry memory: the driver holds its thread for more than {RELEASE_WAIT:?}: left behind");
        }
    }
}

/// Runs where nothing lies any more: their memory goes back to the driver once
/// the GPU is through with the frame that they go with.
pub(crate) struct Leaving {
    runs: Vec<Run>,
    orders: Sender<Order>,
}

impl Leaving {
    /// After the submit of that frame, on the same `queue`.
    pub fn submitted(self, queue: &wgpu::Queue) {
        queue.on_submitted_work_done(move || drop(self));
    }
}

impl Drop for Leaving {
    /// (At once for a frame that was never submitted: these runs were empty
    /// for a second at least, and one that were still read would read zeros,
    /// or the spare block.)
    fn drop(&mut self) {
        for run in self.runs.drain(..) {
            let _ = self.orders.send(Order::Back(run));
        }
    }
}

/// What a frame does first to use one set of buffers where those before it used
/// the other. Never submitted, it changes nothing for good: what the runs had
/// stays where it is until the arena goes.
pub(crate) struct GoOver {
    from: [wgpu::Buffer; 3],
    to: [wgpu::Buffer; 3],
    parts: Vec<Part>,
    held: Arc<Held>,
    orders: Sender<Order>,
}

impl GoOver {
    /// After the frame's uploads, which go to the buffers that it leaves, and
    /// before all that it draws. In a submit of its own: when wgpu refuses that
    /// of a frame, the next one draws again, but nobody would copy this again.
    /// Nothing in this one takes memory that wgpu lets the card refuse: were it
    /// to fail, the device would be lost, and all of it made again.
    pub fn submit(self, device: &wgpu::Device, queue: &wgpu::Queue, submit: impl FnOnce([wgpu::CommandBuffer; 2])) {
        let encoder = |label| device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some(label) });
        let mut copies = encoder("geometry squeezed");
        for &(stream, at, len) in &self.parts {
            let n = stream as usize;
            copies.copy_buffer_to_buffer(&self.from[n], at, &self.to[n], at, len);
        }
        // what was written through the one set is read through the other: wgpu,
        // for which they have nothing in common, says nothing of it to the GPU
        let mut barrier = encoder("geometry's other buffers");
        let all = vk::PipelineStageFlags::ALL_COMMANDS;
        let memory = [vk::MemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
            .dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE)];
        // SAFETY: an encoder of this device, outside any pass, with no wgpu
        // command in it (wgpu refuses both in one encoder); a barrier names no
        // resource.
        unsafe {
            barrier.as_hal_mut::<Vulkan, _, _>(|hal| {
                if let Some(hal) = hal {
                    let device = &self.held.device;
                    device.cmd_pipeline_barrier(hal.raw_handle(), all, all, vk::DependencyFlags::empty(), &memory, &[], &[]);
                }
            });
        }
        submit([copies.finish(), barrier.finish()]);
        let orders = self.orders;
        queue.on_submitted_work_done(move || {
            let _ = orders.send(Order::Settle);
        });
    }
}

/// The buffers without their memory; the type of memory they take, and whether
/// the GPU reaches it by address (ray tracing).
fn make(device: &wgpu::Device, binding: Binding, descriptors: [&wgpu::BufferDescriptor<'_>; 3]) -> Result<(Held, u32, bool), String> {
    let memory = memory_of(device).ok_or("not a Vulkan device")?;
    // SAFETY: only borrowed to make the buffers below.
    let raw = unsafe { device.as_hal::<Vulkan>() }
        .ok_or("not a Vulkan device")?
        .raw_device()
        .clone();
    let mut held = Held {
        device: raw,
        buffers: [[vk::Buffer::null(); 3]; 2],
        spare: vk::DeviceMemory::null(),
        fence: vk::Fence::null(),
        open: Mutex::new(Vec::new()),
    };
    let mut flags = vk::BufferCreateFlags::SPARSE_BINDING;
    if binding.partly {
        flags |= vk::BufferCreateFlags::SPARSE_RESIDENCY;
    }
    if binding.aliased {
        flags |= vk::BufferCreateFlags::SPARSE_ALIASED;
    }
    let (mut types, mut address) = (u32::MAX, false);
    for (buffer, descriptor) in held.buffers.iter_mut().flat_map(|set| set.iter_mut().zip(descriptors)) {
        let usage = usage(descriptor.usage).ok_or("a usage that this module does not know")?;
        address |= usage.contains(vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS);
        let info = vk::BufferCreateInfo::default()
            .flags(flags)
            .size(descriptor.size)
            .usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        // SAFETY: a valid create info, with features that this device was
        // opened with; `held` destroys the buffer.
        *buffer = unsafe { held.device.create_buffer(&info, None) }
            .map_err(|e| format!("a buffer of {} MB not made ({e})", descriptor.size >> 20))?;
        // SAFETY: just made on this device.
        let needs = unsafe { held.device.get_buffer_memory_requirements(*buffer) };
        if !PAGE.is_multiple_of(needs.alignment) {
            return Err(format!("the card gives memory by {} KB", needs.alignment >> 10));
        }
        types &= needs.memory_type_bits;
    }
    let kind = crate::dedicated::memory_type(&memory, types).ok_or("no video memory for its buffers")?;
    // SAFETY: a valid create info; `held` destroys the fence.
    held.fence = unsafe { held.device.create_fence(&vk::FenceCreateInfo::default(), None) }.map_err(|e| format!("no fence ({e})"))?;
    if !binding.partly {
        held.spare = allocate(&held.device, SPARE, kind, address)?;
        BYTES.fetch_add(SPARE, Ordering::Relaxed);
    }
    Ok((held, kind, address))
}

/// wgpu-hal's `conv::map_buffer_usage`, for the arena's usages.
fn usage(usage: wgpu::BufferUsages) -> Option<vk::BufferUsageFlags> {
    use vk::BufferUsageFlags as V;
    use wgpu::BufferUsages as U;
    let known = [
        (U::COPY_SRC, V::TRANSFER_SRC),
        (U::COPY_DST, V::TRANSFER_DST),
        (U::VERTEX, V::VERTEX_BUFFER),
        (U::INDEX, V::INDEX_BUFFER),
        (U::STORAGE, V::STORAGE_BUFFER),
        (
            U::BLAS_INPUT,
            V::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR | V::SHADER_DEVICE_ADDRESS,
        ),
    ];
    let (mut left, mut flags) = (usage, V::empty());
    for (theirs, ours) in known {
        if usage.contains(theirs) {
            left -= theirs;
            flags |= ours;
        }
    }
    left.is_empty().then_some(flags)
}

fn allocate(device: &ash::Device, bytes: u64, kind: u32, address: bool) -> Result<vk::DeviceMemory, String> {
    if let Some(why) = crate::gpu_alloc::injected_failure(bytes) {
        return Err(why);
    }
    let mut reached = vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
    let mut info = vk::MemoryAllocateInfo::default().allocation_size(bytes).memory_type_index(kind);
    if address {
        info = info.push_next(&mut reached);
    }
    // SAFETY: a type that Vulkan allows for these buffers, on their device.
    unsafe { device.allocate_memory(&info, None) }.map_err(|e| {
        if e == vk::Result::ERROR_OUT_OF_DEVICE_MEMORY {
            crate::gpu_alloc::note_full();
        }
        format!("{} MB of video memory not given: {e}", bytes >> 20)
    })
}

/// What lies behind a part of a buffer that has no memory of its own: nothing,
/// or the spare block as many times as it takes.
fn behind(spare: vk::DeviceMemory, at: u64, len: u64) -> impl Iterator<Item = vk::SparseMemoryBind> {
    let step = if spare == vk::DeviceMemory::null() { len.max(1) } else { SPARE };
    (0..len.div_ceil(step)).map(move |n| {
        vk::SparseMemoryBind::default()
            .resource_offset(at + n * step)
            .size(step.min(len - n * step))
            .memory(spare)
    })
}

/// What an order binds in each buffer of a set.
type Binds = [Vec<vk::SparseMemoryBind>; 3];

/// This memory behind these parts, one after the other.
fn lay(binds: &mut Binds, memory: vk::DeviceMemory, parts: &[Part]) {
    let mut from = 0;
    for &(stream, at, len) in parts {
        let bind = vk::SparseMemoryBind::default().resource_offset(at).size(len);
        binds[stream as usize].push(bind.memory(memory).memory_offset(from));
        from += len;
    }
}

/// No memory of their own behind these.
fn clear(binds: &mut Binds, spare: vk::DeviceMemory, parts: impl IntoIterator<Item = Part>) {
    for (stream, at, len) in parts {
        binds[stream as usize].extend(behind(spare, at, len));
    }
}

/// A run with memory of its size.
fn squeezed(run: &Squeezed, memory: vk::DeviceMemory, spare: vk::DeviceMemory) -> Binds {
    let mut binds = Binds::default();
    lay(&mut binds, memory, &run.kept);
    clear(&mut binds, spare, run.holes.iter().copied());
    binds
}

/// What waits for the thread.
#[derive(Default)]
struct Work {
    give: Vec<(Run, Vec<Part>)>,
    back: Vec<Run>,
    squeeze: VecDeque<Squeezed>,
    /// Those that have memory of their size in the set that no frame uses.
    squeezed: Vec<Squeezed>,
    /// They may have it in the other one too.
    settle: bool,
    /// The driver refused that: it is asked again with the next order.
    refused: bool,
    /// As it refused to take back what is in `back`.
    kept: bool,
    end: bool,
}

impl Work {
    fn add(&mut self, order: Order) {
        (self.refused, self.kept) = (false, false);
        match order {
            Order::Give(run, parts) => self.give.push((run, parts)),
            Order::Back(run) => self.back.push(run),
            Order::Squeeze(runs) => self.squeeze = runs.into(),
            Order::Settle => self.settle = true,
            Order::End => self.end = true,
        }
    }

    /// What goes back, unless the driver has just refused to take it.
    fn leaving(&mut self) -> Option<Vec<Run>> {
        (!self.kept && !self.back.is_empty()).then(|| std::mem::take(&mut self.back))
    }

    /// The driver refused to take these back: they stay as they are until the
    /// next order.
    fn keep(&mut self, runs: Vec<Run>) {
        (self.back, self.kept) = (runs, true);
    }

    /// Nothing, before another order comes.
    fn none(&self) -> bool {
        let back = !self.back.is_empty() && !self.kept;
        let settle = self.settle && !self.refused;
        self.give.is_empty() && !back && self.squeeze.is_empty() && !settle && !self.end
    }
}

/// The device is gone: nothing more is asked of it.
struct Lost;

/// The thread's side of [`Blocks`].
struct Binder {
    /// Its share of the buffers, and of the device; None once it has let go
    /// of them.
    held: Option<(Arc<Held>, wgpu::Device)>,
    queue: vk::Queue,
    kind: u32,
    address: bool,
    ending: Ending,
}

impl Drop for Binder {
    /// The end of the thread, whatever it comes from. Its shares are never the
    /// last ones: the arena keeps its own until it knows of this end. When it
    /// has stopped waiting for it, the buffers and the device stay as they are:
    /// nothing of a renderer that is gone may be destroyed from here.
    fn drop(&mut self) {
        let (end, over) = &*self.ending;
        let mut end = lock(end);
        let held = self.held.take();
        if *end == End::Abandoned {
            std::mem::forget(held);
        } else {
            drop(held);
            *end = End::Over;
            over.notify_all();
        }
    }
}

impl Binder {
    fn run(self, sizes: [u64; 3], orders: &Receiver<Order>, answers: &Sender<Answer>) {
        let Some((held, _)) = &self.held else { return };
        if held.spare != vk::DeviceMemory::null() {
            let all = std::array::from_fn(|n| behind(held.spare, 0, sizes[n]).collect());
            match self.bind(held, &held.buffers, &all) {
                Ok(Ok(took)) => slow("the empty ones bound", 1, took, took),
                Ok(Err(why)) => {
                    log::warn!("geometry memory: no block behind what is empty: {why}");
                    return;
                }
                Err(Lost) => return,
            }
        }
        // (the set that no frame uses)
        let mut other = 1;
        let mut work = Work::default();
        loop {
            if work.none() {
                let Ok(order) = orders.recv() else { return };
                crate::frame_priority::apply();
                work.add(order);
            }
            orders.try_iter().for_each(|order| work.add(order));
            if work.end || self.next(held, &mut work, &mut other, answers).is_err() {
                return;
            }
        }
    }

    /// The most urgent part of it: all that a mesh may wait for, then all that
    /// goes back, then one run of a squeeze, so that no display waits for more
    /// than one of them.
    fn next(&self, held: &Held, work: &mut Work, other: &mut usize, answers: &Sender<Answer>) -> Result<(), Lost> {
        if !work.give.is_empty() {
            return self.give(held, std::mem::take(&mut work.give), answers);
        }
        if let Some(runs) = work.leaving() {
            if !self.back(held, &runs, answers)? {
                work.keep(runs);
            }
            return Ok(());
        }
        if work.settle && !work.refused {
            if let Some(run) = work.squeezed.pop() {
                if !self.settle(held, 1 - *other, &run)? {
                    work.squeezed.push(run);
                    work.refused = true;
                }
            } else {
                (work.settle, *other) = (false, 1 - *other);
                let _ = answers.send(Answer::Settled);
            }
            return Ok(());
        }
        if let Some(run) = work.squeeze.pop_front() {
            if self.squeeze(held, *other, &run)? {
                work.squeezed.push(run);
            } else {
                // (nor for the others)
                work.squeeze.clear();
            }
            if work.squeeze.is_empty() {
                let done = work.squeezed.iter().map(|squeezed| squeezed.run).collect();
                let _ = answers.send(Answer::Squeezed(done));
            }
        }
        Ok(())
    }

    fn piece(&self, held: &Held, bytes: u64) -> Result<Piece, String> {
        let memory = allocate(&held.device, bytes, self.kind, self.address)?;
        BYTES.fetch_add(bytes, Ordering::Relaxed);
        Ok((memory, bytes))
    }

    fn give(&self, held: &Held, wanted: Vec<(Run, Vec<Part>)>, answers: &Sender<Answer>) -> Result<(), Lost> {
        let began = Instant::now();
        let (mut binds, mut given) = (Binds::default(), Vec::with_capacity(wanted.len()));
        for (run, parts) in wanted {
            match self.piece(held, bytes_of(&parts)) {
                Ok(piece) => {
                    lay(&mut binds, piece.0, &parts);
                    given.push((run, piece));
                }
                Err(why) => {
                    let _ = answers.send(Answer::Refused(run, why));
                }
            }
        }
        if given.is_empty() {
            return Ok(());
        }
        let allocated = began.elapsed();
        let bound = self.bind(held, &held.buffers, &binds);
        if let Ok(Err(why)) = &bound {
            for (run, piece) in given {
                // SAFETY: made above, never bound.
                unsafe { held.free([piece]) };
                let _ = answers.send(Answer::Refused(run, why.clone()));
            }
            return Ok(());
        }
        let mut open = lock(&held.open);
        for &(run, piece) in &given {
            match open.iter_mut().find(|behind| behind.run == run) {
                Some(behind) => behind.pieces.push(piece),
                None => open.push(Behind {
                    run,
                    pieces: vec![piece],
                    before: Vec::new(),
                }),
            }
        }
        drop(open);
        if let Ok(took) = bound? {
            slow("blocks opened", given.len(), allocated, allocated + took);
        }
        for (run, _) in given {
            let _ = answers.send(Answer::Open(run));
        }
        Ok(())
    }

    /// False when the driver refuses: nothing has changed.
    fn back(&self, held: &Held, runs: &[Run], answers: &Sender<Answer>) -> Result<bool, Lost> {
        let mut binds = Binds::default();
        clear(&mut binds, held.spare, runs.iter().flat_map(|run| run.parts()));
        let bound = match self.bind(held, &held.buffers, &binds)? {
            Ok(took) => took,
            Err(why) => {
                log::warn!("geometry memory: {} blocks not given back: {why}", runs.len());
                return Ok(false);
            }
        };
        let began = Instant::now();
        let mut open = lock(&held.open);
        for &run in runs {
            let Some(n) = open.iter().position(|behind| behind.run == run) else {
                debug_assert!(false, "{run:?} was never open");
                continue;
            };
            let gone = open.swap_remove(n);
            debug_assert!(gone.before.is_empty(), "{run:?} left on its way to memory of its size");
            // SAFETY: bound nowhere any more, and the GPU is through with what
            // lay there (`Leaving`).
            let bytes = unsafe { held.free(gone.pieces) };
            let _ = answers.send(Answer::Gone(run, bytes));
        }
        drop(open);
        slow("blocks given back", runs.len(), bound, bound + began.elapsed());
        Ok(true)
    }

    /// Memory of its size behind this run in the set `other`. False when there
    /// is none: it stays as it was.
    fn squeeze(&self, held: &Held, other: usize, run: &Squeezed) -> Result<bool, Lost> {
        let began = Instant::now();
        let piece = match self.piece(held, bytes_of(&run.kept)) {
            Ok(piece) => piece,
            Err(why) => {
                log::debug!("geometry memory: a run not squeezed: {why}");
                return Ok(false);
            }
        };
        let allocated = began.elapsed();
        let bound = self.bind(held, &held.buffers[other..=other], &squeezed(run, piece.0, held.spare));
        if let Ok(Err(why)) = &bound {
            log::warn!("geometry memory: a run not squeezed: {why}");
            // SAFETY: made above, never bound.
            unsafe { held.free([piece]) };
            return Ok(false);
        }
        let mut open = lock(&held.open);
        if let Some(behind) = open.iter_mut().find(|behind| behind.run == run.run) {
            behind.before = std::mem::replace(&mut behind.pieces, vec![piece]);
            let before = behind.before.iter().map(|&(_, bytes)| bytes).sum();
            PASSING.fetch_add(before, Ordering::Relaxed);
        } else {
            debug_assert!(false, "{:?} was never open", run.run);
        }
        drop(open);
        if let Ok(took) = bound? {
            slow("blocks squeezed", 1, allocated, allocated + took);
        }
        Ok(true)
    }

    /// The same behind it in the set `left`; what it had before goes back.
    /// False when the driver refuses: nothing has changed.
    fn settle(&self, held: &Held, left: usize, run: &Squeezed) -> Result<bool, Lost> {
        let mut open = lock(&held.open);
        let Some(behind) = open.iter_mut().find(|behind| behind.run == run.run) else {
            debug_assert!(false, "{:?} was never open", run.run);
            return Ok(true);
        };
        let memory = behind.pieces[0].0;
        match self.bind(held, &held.buffers[left..=left], &squeezed(run, memory, held.spare))? {
            Ok(took) => slow("blocks settled", 1, took, took),
            Err(why) => {
                log::warn!("geometry memory: what a run had is not given back: {why}");
                return Ok(false);
            }
        }
        // SAFETY: behind neither set any more, and the GPU is through with the
        // frames that used the one left (`GoOver`).
        unsafe { held.free_before(behind) };
        Ok(true)
    }

    /// Binds these parts in the buffers of these sets, and waits until it is
    /// done: no picture is shown meanwhile (present_apart.rs). The time it
    /// took, once begun, or why the driver did not take the order.
    fn bind(&self, held: &Held, sets: &[[vk::Buffer; 3]], binds: &Binds) -> Result<Result<Duration, String>, Lost> {
        let buffers: Vec<_> = sets
            .iter()
            .flat_map(|set| set.iter().zip(binds))
            .filter(|(_, binds)| !binds.is_empty())
            .map(|(&buffer, binds)| vk::SparseBufferMemoryBindInfo::default().buffer(buffer).binds(binds))
            .collect();
        let order = [vk::BindSparseInfo::default().buffer_binds(&buffers)];
        let _apart = crate::present_apart::ordering();
        let began = Instant::now();
        // SAFETY: parts within the buffers, whole pages of them, that nothing
        // uses: not open yet, left (`Leaving`), with no mesh since the frames
        // that the GPU is through with, or of a set that no frame uses
        // (`GoOver`). The queue is only used here, one at a time, and nobody
        // waits for the whole device meanwhile (`QUEUE`). The fence is not
        // pending: it is only used here, waited for and reset each time, and
        // never again after a wait that failed.
        let waited = unsafe {
            {
                let _alone = QUEUE.lock();
                if let Err(e) = held.device.queue_bind_sparse(self.queue, &order, held.fence) {
                    if e == vk::Result::ERROR_OUT_OF_DEVICE_MEMORY {
                        crate::gpu_alloc::note_full();
                    }
                    return Ok(Err(format!("the driver binds no memory ({e})")));
                }
            }
            held.device
                .wait_for_fences(&[held.fence], true, u64::MAX)
                .and_then(|()| held.device.reset_fences(&[held.fence]))
        };
        match waited {
            Ok(()) => Ok(Ok(began.elapsed())),
            Err(e) => {
                log::warn!("geometry memory: the device was lost while it bound memory ({e})");
                Err(Lost)
            }
        }
    }
}

/// (`first`: the time of the first of the two calls that it takes)
fn slow(what: &str, blocks: usize, first: Duration, all: Duration) {
    if all >= SLOW {
        let ms = |time: Duration| time.as_secs_f32() * 1e3;
        log::info!(
            "geometry memory: {blocks} {what} in {:.1} ms, {:.1} of them for the first half",
            ms(all),
            ms(first)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arena::in_place::Kind;

    fn family(count: u32, flags: vk::QueueFlags) -> vk::QueueFamilyProperties {
        vk::QueueFamilyProperties {
            queue_count: count,
            queue_flags: flags,
            ..Default::default()
        }
    }

    #[test]
    fn another_queue_than_wgpus_binds_the_memory() {
        use vk::QueueFlags as F;
        let all = F::GRAPHICS | F::COMPUTE | F::TRANSFER | F::SPARSE_BINDING;
        let with = vk::PhysicalDeviceFeatures::default().sparse_binding(true);
        let rtx = [
            family(16, all),
            family(2, F::TRANSFER | F::SPARSE_BINDING),
            family(8, F::COMPUTE | F::TRANSFER | F::SPARSE_BINDING),
            family(1, F::TRANSFER | F::VIDEO_DECODE_KHR),
            family(1, F::TRANSFER | F::SPARSE_BINDING | F::OPTICAL_FLOW_NV),
        ];
        let partly = with.sparse_residency_buffer(true);
        const TB: u64 = 1 << 40;
        let binds = |partly, aliased| Binding {
            family: 1,
            partly,
            aliased,
        };
        assert_eq!(choose(&partly.sparse_residency_aliased(true), TB, &rtx), Some(binds(true, true)));
        // a GTX 660, whose buffers need memory everywhere, and cannot say that
        // two of them have the same
        assert_eq!(choose(&with, TB, &rtx[..2]), Some(binds(false, false)));
        // one that computes rather than none
        let amd = [
            family(1, all),
            family(2, F::COMPUTE | F::TRANSFER | F::SPARSE_BINDING),
            family(1, F::TRANSFER),
        ];
        assert_eq!(choose(&partly, TB, &amd).map(|b| b.family), Some(1));
        // wgpu's own never does, nor a card without the feature, or without
        // the addresses
        assert_eq!(choose(&partly, TB, &rtx[..1]), None);
        assert_eq!(choose(&partly, TB, &[family(1, all), family(0, all)]), None);
        assert_eq!(choose(&vk::PhysicalDeviceFeatures::default(), TB, &rtx), None);
        assert_eq!(choose(&partly, SPACE - 1, &rtx), None);
    }

    #[test]
    fn it_is_for_the_driver_that_was_measured() {
        assert!(wanted(None, 0x10DE, "NVIDIA"));
        assert!(!wanted(None, 0x10DE, "NVK"));
        assert!(!wanted(None, 0x1002, "AMD proprietary driver"));
        assert!(!wanted(Some("0"), 0x10DE, "NVIDIA"));
        assert!(wanted(Some("1"), 0x1002, "AMD proprietary driver"));
        assert!(wanted(Some("whole"), 0x10DE, "NVIDIA"));
    }

    #[test]
    fn what_has_no_memory_has_the_spare_block_behind_it() {
        let parts = |spare, at, len| behind(spare, at, len).map(|b| (b.resource_offset, b.size)).collect::<Vec<_>>();
        let spare = vk::DeviceMemory::from_raw(7);
        assert_eq!(
            parts(spare, 100 << 20, 6 << 20),
            [(100 << 20, 4 << 20), (104 << 20, 2 << 20)],
            "the second stream of a block"
        );
        assert!(behind(spare, 0, 64 << 20).all(|b| b.memory == spare && b.memory_offset == 0));
        assert_eq!(behind(spare, 0, 64 << 20).count(), 16);
        // nothing where the card lets it be so
        let none = vk::DeviceMemory::null();
        assert_eq!(parts(none, 12 << 20, 12 << 20), [(12 << 20, 12 << 20)]);
        assert!(behind(none, 0, 1 << 20).all(|b| b.memory == none));
    }

    #[test]
    fn the_usages_are_wgpus() {
        use vk::BufferUsageFlags as V;
        use wgpu::BufferUsages as U;
        let copied = U::COPY_SRC | U::COPY_DST;
        assert_eq!(usage(U::INDEX | copied), Some(V::INDEX_BUFFER | V::TRANSFER_SRC | V::TRANSFER_DST));
        let traced = usage(U::VERTEX | copied | U::BLAS_INPUT | U::STORAGE).unwrap();
        assert!(traced.contains(V::SHADER_DEVICE_ADDRESS | V::STORAGE_BUFFER | V::VERTEX_BUFFER));
        assert!(traced.contains(V::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR));
        assert_eq!(usage(U::VERTEX | U::UNIFORM), None, "one it does not know");
    }

    fn talk() -> (Talk, Receiver<Order>, Sender<Answer>) {
        let (orders, told) = std::sync::mpsc::channel();
        let (answer, answers) = std::sync::mpsc::channel();
        let talk = Talk {
            orders,
            answers,
            asked: Vec::new(),
        };
        (talk, told, answer)
    }

    const BLOCKS: [Run; 2] = [
        Run {
            kind: Kind::Plain,
            first: 0,
            units: 1,
        },
        Run {
            kind: Kind::Indices,
            first: 4,
            units: 2,
        },
    ];

    /// A mesh that waits for a block never waits for a thread that is gone,
    /// and no block stays asked for in vain.
    #[test]
    fn a_thread_that_is_gone_refuses_what_it_was_asked_for() {
        let (mut talk, told, answer) = talk();
        assert!(talk.hear(Duration::ZERO).is_none());
        for run in BLOCKS {
            talk.ask(run);
        }
        assert!(matches!(told.try_recv(), Ok(Order::Give(run, parts)) if run == BLOCKS[0] && bytes_of(&parts) == run.bytes()));
        answer.send(Answer::Open(BLOCKS[0])).unwrap();
        assert!(matches!(talk.hear(Duration::ZERO), Some(Answer::Open(run)) if run == BLOCKS[0]));
        assert!(talk.hear(Duration::from_millis(1)).is_none(), "not answered yet");
        drop((told, answer));
        assert!(matches!(talk.hear(Duration::from_secs(9)), Some(Answer::Refused(run, _)) if run == BLOCKS[1]));
        assert!(talk.hear(Duration::from_secs(9)).is_none(), "nothing is waited for");
        talk.ask(BLOCKS[0]);
        assert!(matches!(talk.hear(Duration::ZERO), Some(Answer::Refused(run, _)) if run == BLOCKS[0]));
    }

    #[test]
    fn what_leaves_with_a_frame_goes_back_when_the_frame_is_through() {
        let (talk, told, _answer) = talk();
        let leaving = Leaving {
            runs: BLOCKS.to_vec(),
            orders: talk.orders.clone(),
        };
        assert!(told.try_recv().is_err());
        drop(leaving);
        let back: Vec<Run> = told
            .try_iter()
            .map(|order| match order {
                Order::Back(run) => run,
                _ => panic!("only what leaves"),
            })
            .collect();
        assert_eq!(back, BLOCKS);
    }

    /// A driver that refuses to take a block back is asked again, not without
    /// end: the thread rests until the next order. What it refuses does not
    /// hold up the rest.
    #[test]
    fn what_the_driver_does_not_take_back_goes_with_the_next_order() {
        let mut work = Work::default();
        work.add(Order::Back(BLOCKS[0]));
        assert!(!work.none());
        let runs = work.leaving().unwrap();
        assert!(work.none(), "it is being given back");
        work.keep(runs);
        assert!(work.none() && work.leaving().is_none(), "refused: not again at once");
        work.add(Order::Back(BLOCKS[1]));
        assert!(!work.none());
        assert_eq!(work.leaving().unwrap(), BLOCKS, "both, with the next order");
        work.keep(BLOCKS.to_vec());
        work.add(Order::Settle);
        let runs = work.leaving().unwrap();
        work.keep(runs);
        assert!(!work.none(), "what settles does not wait for them");
        work.settle = false;
        assert!(work.none());
    }

    #[test]
    fn a_run_covers_whole_pages_of_each_buffer() {
        for kind in [Kind::Plain, Kind::Skinned, Kind::Indices] {
            let run = Run { kind, first: 3, units: 2 };
            let sum: u64 = run.parts().map(|(_, _, len)| len).sum();
            assert_eq!(sum, run.bytes());
            assert!(run.parts().all(|(_, at, len)| at.is_multiple_of(PAGE) && len.is_multiple_of(PAGE)));
        }
    }
}
