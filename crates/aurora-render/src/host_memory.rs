//! Memory of the PC that the GPU copies from, mapped for its whole life: the
//! staging memory of the streamed uploads (upload.rs) where the backend is
//! Vulkan.
//!
//! wgpu lets no copy read a buffer that the CPU has mapped. To hand one
//! texture over, the whole chunk that holds it is closed, unmapped once
//! nobody writes in it, copied from, and mapped again a few frames later;
//! and it comes back only when nothing in it waits any more. Where the
//! card has no Resizable BAR, those chunks lie in the 214 MB of video
//! memory that the whole desktop shares (#2171), so there are 64 MB of them
//! in all: in the arrival at a busy region the meshes held every one of
//! them, and no texture was made for a second.
//!
//! Vulkan has no such rule for memory that is coherent: the CPU may write a
//! part of it while the GPU reads another. One buffer in the PC's own memory
//! is enough then, a region of it can be copied as soon as it is written, and
//! each one comes back by itself. All the jobs can write at once, too: they
//! write to memory, not through the card's bus.
//!
//! The buffer and its memory are made here with ash and handed to wgpu
//! (`create_buffer_from_hal`), whose copies read it like any other. Not
//! used where the backend is not Vulkan, nor when the driver refuses the
//! memory: upload.rs then keeps to the chunks that wgpu maps.

#[cfg(not(target_vendor = "apple"))]
use std::ptr::NonNull;

/// The buffer, its memory, and where the CPU sees it.
#[cfg(not(target_vendor = "apple"))]
struct Mapped {
    device: ash::Device,
    buffer: ash::vk::Buffer,
    memory: ash::vk::DeviceMemory,
    base: NonNull<u8>,
}

// SAFETY: `base` is where the memory is mapped, until the drop below; what is
// written there is the business of `HostMemory::region`. The rest are handles.
#[cfg(not(target_vendor = "apple"))]
unsafe impl Send for Mapped {}
// SAFETY: as above.
#[cfg(not(target_vendor = "apple"))]
unsafe impl Sync for Mapped {}

#[cfg(not(target_vendor = "apple"))]
impl Drop for Mapped {
    fn drop(&mut self) {
        // SAFETY: the last holder is either wgpu, which has let go of the
        // buffer (after the last submission that read it), or a
        // `HostMemory`, which keeps the device alive; nobody writes there any
        // more. Freeing the memory ends its mapping.
        unsafe {
            self.device.destroy_buffer(self.buffer, None);
            self.device.free_memory(self.memory, None);
        }
    }
}

/// One buffer in the memory of the PC, that the CPU writes and the GPU copies
/// from at any time.
pub(crate) struct HostMemory {
    /// Shared with wgpu, which gives its part back when it destroys the
    /// buffer: at a device loss it does so at once, while a job may still be
    /// writing. (First: freed while the device below is still there.)
    #[cfg(not(target_vendor = "apple"))]
    mapped: std::sync::Arc<Mapped>,
    #[cfg(target_vendor = "apple")]
    mapped: std::convert::Infallible,
    buffer: wgpu::Buffer,
    bytes: u64,
    _device: wgpu::Device,
}

impl HostMemory {
    /// `bytes` of memory, whole megabytes. None where the backend is not
    /// Vulkan, or when the driver refuses.
    #[cfg(not(target_vendor = "apple"))]
    pub fn new(device: &wgpu::Device, bytes: u64) -> Option<Self> {
        let mapped = std::sync::Arc::new(make(device, bytes)?);
        let theirs = mapped.clone();
        // SAFETY: the buffer lives as long as `mapped`, of which wgpu keeps a
        // share until it is through with the buffer; wgpu never maps it (its
        // usage has no MAP_*).
        let hal = unsafe { wgpu::hal::vulkan::Buffer::from_raw_externally_owned(mapped.buffer, Box::new(move || drop(theirs))) };
        // SAFETY: made on this device, of this size, with the one usage told.
        // No byte is copied from it before a job wrote it.
        let buffer = unsafe {
            device.create_buffer_from_hal::<wgpu::hal::api::Vulkan>(
                hal,
                &wgpu::BufferDescriptor {
                    label: Some("streaming staging"),
                    size: bytes,
                    usage: wgpu::BufferUsages::COPY_SRC,
                    mapped_at_creation: false,
                },
            )
        };
        Some(HostMemory {
            mapped,
            buffer,
            bytes,
            _device: device.clone(),
        })
    }

    #[cfg(target_vendor = "apple")]
    pub fn new(_: &wgpu::Device, _: u64) -> Option<Self> {
        None
    }

    pub fn buffer(&self) -> &wgpu::Buffer {
        &self.buffer
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// `size` bytes from `offset`, to write.
    ///
    /// # Safety
    ///
    /// Nobody else uses these bytes while the view lives: no other view, and
    /// no copy of the GPU.
    pub unsafe fn region(&self, offset: u64, size: u64) -> wgpu::WriteOnly<'_, [u8]> {
        assert!(offset <= self.bytes && size <= self.bytes - offset);
        #[cfg(not(target_vendor = "apple"))]
        // SAFETY: within the mapped memory (above), which lives as long as
        // `self`; alone there, says the caller.
        unsafe {
            let start = self.mapped.base.add(offset as usize);
            wgpu::WriteOnly::new(NonNull::slice_from_raw_parts(start, size as usize))
        }
        #[cfg(target_vendor = "apple")]
        match self.mapped {}
    }
}

/// The memory of the PC that the driver gives to the GPU, in bytes: half of
/// all there is with NVIDIA's driver on Windows, most of it with others. None
/// where the backend is not Vulkan.
#[cfg(not(target_vendor = "apple"))]
pub(crate) fn available(device: &wgpu::Device) -> Option<u64> {
    // SAFETY: only borrowed for the two queries below.
    let hal = unsafe { device.as_hal::<wgpu::hal::api::Vulkan>() }?;
    // SAFETY: a read-only query, valid from any thread.
    let memory = unsafe {
        hal.shared_instance()
            .raw_instance()
            .get_physical_device_memory_properties(hal.raw_physical_device())
    };
    let of = memory_type(&memory, u32::MAX)?;
    let heap = memory.memory_types_as_slice()[of as usize].heap_index;
    memory.memory_heaps_as_slice().get(heap as usize).map(|heap| heap.size)
}

#[cfg(target_vendor = "apple")]
pub(crate) fn available(_: &wgpu::Device) -> Option<u64> {
    None
}

#[cfg(not(target_vendor = "apple"))]
fn make(device: &wgpu::Device, bytes: u64) -> Option<Mapped> {
    use ash::vk;
    if bytes == 0 {
        return None;
    }
    // SAFETY: the hal device is only borrowed for this call, to make the
    // buffer and its memory.
    let hal = unsafe { device.as_hal::<wgpu::hal::api::Vulkan>() }?;
    // SAFETY: a read-only query, valid from any thread.
    let memory = unsafe {
        hal.shared_instance()
            .raw_instance()
            .get_physical_device_memory_properties(hal.raw_physical_device())
    };
    let raw = hal.raw_device();
    let refused = |what: &str, e: vk::Result| log::warn!("staging memory: {what} ({e}), wgpu's mapped chunks instead");
    let info = vk::BufferCreateInfo::default()
        .size(bytes)
        .usage(vk::BufferUsageFlags::TRANSFER_SRC)
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    // SAFETY: a valid create info on the device wgpu opened; destroyed on
    // every path below that does not return it.
    let buffer = unsafe { raw.create_buffer(&info, None) }
        .inspect_err(|e| refused("buffer not made", *e))
        .ok()?;
    // SAFETY: the buffer was just made on this device.
    let needs = unsafe { raw.get_buffer_memory_requirements(buffer) };
    let given = memory_type(&memory, needs.memory_type_bits).and_then(|of| {
        let info = vk::MemoryAllocateInfo::default().allocation_size(needs.size).memory_type_index(of);
        // SAFETY: a type that Vulkan allows for this buffer.
        unsafe { raw.allocate_memory(&info, None) }
            .inspect_err(|e| refused("not given", *e))
            .ok()
    });
    let Some(given) = given else {
        // SAFETY: not used anywhere yet.
        unsafe { raw.destroy_buffer(buffer, None) };
        return None;
    };
    // SAFETY: both were just made for each other, and the type can be mapped.
    let mapped = unsafe {
        raw.bind_buffer_memory(buffer, given, 0)
            .and_then(|()| raw.map_memory(given, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty()))
    };
    let base = mapped
        .inspect_err(|e| refused("not mapped", *e))
        .ok()
        .and_then(|p| NonNull::new(p.cast()));
    let Some(base) = base else {
        // SAFETY: not used anywhere yet.
        unsafe {
            raw.destroy_buffer(buffer, None);
            raw.free_memory(given, None);
        }
        return None;
    };
    Some(Mapped {
        device: raw.clone(),
        buffer,
        memory: given,
        base,
    })
}

/// The type of memory for it among those `bits` allows: seen by the CPU
/// without a flush, in the PC's own memory rather than the card's, and
/// cached, so that a job may write it in any order.
#[cfg(not(target_vendor = "apple"))]
fn memory_type(memory: &ash::vk::PhysicalDeviceMemoryProperties, bits: u32) -> Option<u32> {
    use ash::vk::MemoryPropertyFlags as F;
    let needed = F::HOST_VISIBLE | F::HOST_COHERENT;
    let plain = needed | F::DEVICE_LOCAL | F::HOST_CACHED;
    let types = memory.memory_types_as_slice();
    (0..types.len())
        .filter(|&i| bits & (1 << i) != 0 && types[i].property_flags.contains(needed) && plain.contains(types[i].property_flags))
        // (the first one among equals)
        .min_by_key(|&i| {
            let flags = types[i].property_flags;
            (flags.contains(F::DEVICE_LOCAL), !flags.contains(F::HOST_CACHED))
        })
        .map(|i| i as u32)
}

#[cfg(all(test, not(target_vendor = "apple")))]
mod tests {
    use super::*;
    use ash::vk::MemoryPropertyFlags as F;

    fn types(flags: &[F]) -> ash::vk::PhysicalDeviceMemoryProperties {
        let mut memory = ash::vk::PhysicalDeviceMemoryProperties {
            memory_type_count: flags.len() as u32,
            ..Default::default()
        };
        for (to, &flags) in memory.memory_types.iter_mut().zip(flags) {
            to.property_flags = flags;
        }
        memory
    }

    #[test]
    fn it_lies_in_the_memory_of_the_pc() {
        let host = F::HOST_VISIBLE | F::HOST_COHERENT;
        // a card with a window on its memory, then two kinds of the PC's
        let nvidia = types(&[F::empty(), F::DEVICE_LOCAL, host, host | F::HOST_CACHED, F::DEVICE_LOCAL | host]);
        assert_eq!(memory_type(&nvidia, u32::MAX), Some(3));
        assert_eq!(memory_type(&nvidia, 0b10111), Some(2), "as the buffer allows");
        assert_eq!(memory_type(&nvidia, 0b10011), Some(4), "the card's when there is nothing else");
        // one memory for both, as in an integrated GPU or a software one
        assert_eq!(memory_type(&types(&[F::DEVICE_LOCAL | host | F::HOST_CACHED]), u32::MAX), Some(0));
        // never one that asks for a flush, nor of a special kind
        let others = [F::HOST_VISIBLE | F::HOST_CACHED, host | F::DEVICE_COHERENT_AMD, F::DEVICE_LOCAL];
        assert_eq!(memory_type(&types(&others), u32::MAX), None);
    }

    /// What a job writes is what the GPU copies, with no unmapping, while
    /// other parts are written; and the memory outlives a device that wgpu
    /// lets go of (GPU test).
    #[test]
    #[ignore]
    fn the_gpu_reads_what_was_written() {
        let _gpu = crate::test_gpu::lock();
        // (the default adapter is DX12 where there is no Vulkan driver)
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no Vulkan adapter: skipped");
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        assert!(available(&device).is_some_and(|bytes| bytes > 256 << 20));
        const PART: usize = 1 << 20;
        let memory = HostMemory::new(&device, 4 * PART as u64).expect("memory");
        let dst = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: crate::readback::readback_size(PART as u64),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        for round in 0..8usize {
            let part = round % 4;
            let data: Vec<u8> = (0..PART).map(|b| (b * 7 + round * 101) as u8).collect();
            // SAFETY: the round before is over, and was the only copy.
            unsafe { memory.region((part * PART) as u64, PART as u64) }.copy_from_slice(&data);
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            encoder.copy_buffer_to_buffer(memory.buffer(), (part * PART) as u64, &dst, 0, PART as u64);
            queue.submit([encoder.finish()]);
            // SAFETY: a part that no copy reads.
            unsafe { memory.region(((part + 1) % 4 * PART) as u64, PART as u64) }.fill(0xEE);
            dst.map_async(wgpu::MapMode::Read, .., |r| r.expect("map"));
            device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            assert!(dst.get_mapped_range(..).expect("mapped")[..PART] == data[..], "round {round}");
            dst.unmap();
        }
        // as at a device loss: wgpu lets go of the buffer, a job still writes
        memory.buffer().destroy();
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        drop((device, queue, dst));
        // SAFETY: nothing reads it any more.
        unsafe { memory.region(0, 4 * PART as u64) }.fill(1);
    }
}
