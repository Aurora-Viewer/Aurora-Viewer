//! `VK_EXT_device_fault`: asked for when the device is created, on every
//! way it opens (main_thread.rs `open_device`, dlss.rs, frame_gen_present.rs,
//! xr_device.rs), and read once after a loss. Nothing is removed from what
//! wgpu or those paths ask for. While the pass markers are asked for
//! (after_loss.rs), their `VK_AMD_buffer_marker` too (not on the XR device).
//! On the same ways, the queue that lets the geometry's memory grow in place
//! (geometry_memory.rs; not on the XR device either).
use super::model::{FaultStatus, MAX_ADDRESSES, MAX_VENDORS, PASS_COUNT, Report};
use ash::{amd, ext, vk};
use std::ffi::CStr;
use wgpu::hal::api::Vulkan;

/// Whether the device is asked for the driver's fault report, for the pass
/// markers, and for what the geometry's memory grows in place with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Plan {
    /// The driver offers the extension and its `deviceFault` feature.
    pub(crate) offered: bool,
    /// The device is asked for it: offered, and not `AURORA_GPU_DEVICE_FAULT=0`.
    pub(crate) enabled: bool,
    /// The markers are asked for (after_loss.rs).
    pub(crate) markers_asked: bool,
    /// They are by themselves, after a loss: not with `AURORA_GPU_MARKERS=1`.
    pub(crate) markers_by_itself: bool,
    /// The driver offers `VK_AMD_buffer_marker`.
    pub(crate) markers_offered: bool,
    /// The device is asked for it: asked for and offered.
    pub(crate) markers: bool,
    /// With the markers: device-coherent memory for them
    /// (`VK_AMD_device_coherent_memory`), where offered, so that the GPU's
    /// last writes are not left in its caches by a hang.
    pub(crate) coherent: bool,
    /// How the geometry's memory grows in place, where offered
    /// (geometry_memory.rs).
    pub(crate) geometry: Option<crate::geometry_memory::Binding>,
}

/// What the device is asked for besides wgpu's own: the features to chain
/// into its creation, kept by the caller until it is created.
pub(crate) struct Features {
    fault: vk::PhysicalDeviceFaultFeaturesEXT<'static>,
    coherent: vk::PhysicalDeviceCoherentMemoryFeaturesAMD<'static>,
}

impl Plan {
    /// What `adapter` offers; nothing on an adapter that is not Vulkan.
    pub(crate) fn query(adapter: &wgpu::Adapter) -> Self {
        let off = std::env::var("AURORA_GPU_DEVICE_FAULT").is_ok_and(|v| v.trim() == "0");
        let (markers, by_itself) = super::after_loss::asked();
        let offers = Offers::of(adapter);
        Self {
            geometry: crate::geometry_memory::offered(adapter),
            markers_by_itself: by_itself,
            ..Self::choose(offers.fault, off).with_markers(markers, offers.markers, offers.coherent)
        }
    }

    fn choose(offered: bool, off: bool) -> Self {
        Self {
            offered,
            enabled: offered && !off,
            ..Self::default()
        }
    }

    fn with_markers(mut self, asked: bool, offered: bool, coherent: bool) -> Self {
        self.markers_asked = asked;
        self.markers_offered = offered;
        self.markers = asked && offered;
        self.coherent = self.markers && coherent;
        self
    }

    /// The device is asked for anything of these.
    pub(crate) fn asks(&self) -> bool {
        self.enabled || self.markers || self.geometry.is_some()
    }

    /// For a device that is not opened by [`crate::geometry_memory::open_hal`].
    pub(crate) fn without_geometry(&mut self) {
        self.geometry = None;
    }

    /// Not asked for: the device did not open with them.
    pub(crate) fn disable(&mut self) {
        self.without_geometry();
        self.enabled = false;
        self.markers = false;
        self.coherent = false;
    }

    /// `open` with what is asked for; refused with it, again without what
    /// [`Self::refused`] gives up (the plan then says so), so that nothing
    /// else the device was asked for is given up for it.
    pub(crate) fn or_without<T, E: std::fmt::Display>(&mut self, mut open: impl FnMut(&Self) -> Result<T, E>) -> Result<T, E> {
        loop {
            match open(self) {
                Err(e) if self.asks() => self.refused(&e),
                opened => return opened,
            }
        }
    }

    /// The device did not open with them (`e`): not asked for again, and
    /// the log says why. The geometry's queue goes first, alone, then the
    /// fault report and the markers.
    pub(crate) fn refused(&mut self, e: &dyn std::fmt::Display) {
        if self.geometry.take().is_some() {
            log::warn!("the GPU device does not open with the geometry's own memory queue ({e}): asked again without it");
            return;
        }
        if self.markers && self.enabled {
            log::warn!("the GPU device does not open with the driver's fault report and the pass markers ({e}): asked again without them");
        } else if self.markers {
            log::warn!("the GPU device does not open with the pass markers ({e}): asked again without them");
        } else {
            log::warn!("the GPU device does not open with the driver's fault report ({e}): asked again without it");
        }
        self.disable();
    }

    /// The features [`Plan::add`] chains.
    pub(crate) fn features(&self) -> Features {
        Features {
            fault: self.feature(),
            coherent: vk::PhysicalDeviceCoherentMemoryFeaturesAMD::default().device_coherent_memory(self.coherent),
        }
    }

    /// The feature to chain into the device's creation: `deviceFault`
    /// alone, never the vendor's binary dump.
    pub(crate) fn feature(&self) -> vk::PhysicalDeviceFaultFeaturesEXT<'static> {
        vk::PhysicalDeviceFaultFeaturesEXT::default()
            .device_fault(self.enabled)
            .device_fault_vendor_binary(false)
    }

    /// Adds the extension to `extensions` once, when enabled.
    pub(crate) fn extensions(&self, extensions: &mut Vec<&'static CStr>) {
        if self.enabled && !extensions.contains(&ext::device_fault::NAME) {
            extensions.push(ext::device_fault::NAME);
        }
    }

    /// In a wgpu-hal `open_with_callback` callback: the extensions and
    /// their `features` ([`Plan::features`], kept by the caller until the
    /// device is created), those enabled.
    pub(crate) fn add<'p>(
        &self,
        extensions: &mut Vec<&'static CStr>,
        create_info: &mut vk::DeviceCreateInfo<'p>,
        features: &'p mut Features,
    ) {
        let Features { fault, coherent } = features;
        if self.enabled {
            self.extensions(extensions);
            let info = std::mem::take(create_info);
            *create_info = info.push_next(fault);
        }
        if self.markers {
            for name in self.marker_extensions() {
                if !extensions.contains(&name) {
                    extensions.push(name);
                }
            }
        }
        if self.coherent {
            let info = std::mem::take(create_info);
            *create_info = info.push_next(coherent);
        }
    }

    /// The markers' extensions, when asked for.
    fn marker_extensions(&self) -> impl Iterator<Item = &'static CStr> {
        [
            self.markers.then_some(amd::buffer_marker::NAME),
            self.coherent.then_some(amd::device_coherent_memory::NAME),
        ]
        .into_iter()
        .flatten()
    }
}

/// The device opened the usual way, with the fault report when `plan`
/// asks for it (wgpu's own `request_device` knows nothing of it).
pub(crate) fn open(
    adapter: &wgpu::Adapter,
    descriptor: &wgpu::DeviceDescriptor<'_>,
    plan: &Plan,
) -> Result<(wgpu::Device, wgpu::Queue), String> {
    crate::geometry_memory::device_opening();
    if !plan.asks() {
        return pollster::block_on(adapter.request_device(descriptor)).map_err(|e| e.to_string());
    }
    let mut features = plan.features();
    // SAFETY: the hal adapter is used while `adapter` lives.
    let hal = unsafe { adapter.as_hal::<Vulkan>() }.ok_or("not a Vulkan adapter")?;
    // a refusal is wgpu-hal's panic, taken as the error (super::refusal_as_error)
    // SAFETY: features, limits and hints are the descriptor's, as wgpu's
    // own `request_device` passes them; the callback only adds an
    // extension and a feature the adapter offers, the feature outliving
    // the call.
    let opened = super::refusal_as_error(true, || unsafe {
        crate::geometry_memory::open_hal(
            &hal,
            (descriptor.required_features, &descriptor.required_limits, &descriptor.memory_hints),
            plan.geometry,
            Box::new(|args| plan.add(args.extensions, args.create_info, &mut features)),
        )
    })?;
    drop(hal);
    // SAFETY: opened from this adapter with the descriptor's features.
    unsafe { adapter.create_device_from_hal::<Vulkan>(opened, descriptor) }.map_err(|e| e.to_string())
}

/// What the adapter offers of these.
#[derive(Default)]
struct Offers {
    /// `VK_EXT_device_fault` and its `deviceFault` feature.
    fault: bool,
    /// `VK_AMD_buffer_marker`.
    markers: bool,
    /// `VK_AMD_device_coherent_memory` and its `deviceCoherentMemory`
    /// feature.
    coherent: bool,
}

impl Offers {
    fn of(adapter: &wgpu::Adapter) -> Self {
        // SAFETY: the hal adapter is only read, while `adapter` lives.
        let Some(hal) = (unsafe { adapter.as_hal::<Vulkan>() }) else {
            return Self::default();
        };
        let shared = hal.shared_instance();
        let instance = shared.raw_instance();
        let physical = hal.raw_physical_device();
        // vkGetPhysicalDeviceFeatures2 is core from Vulkan 1.1 only: ash would
        // panic on the missing entry point of a 1.0 instance (as
        // main_thread.rs `descriptors_in_all_pools`)
        // SAFETY: the physical device belongs to this live instance.
        let device_version = unsafe { instance.get_physical_device_properties(physical) }.api_version;
        if shared.instance_api_version() < vk::API_VERSION_1_1 || device_version < vk::API_VERSION_1_1 {
            return Self::default();
        }
        // SAFETY: as above.
        let Ok(extensions) = (unsafe { instance.enumerate_device_extension_properties(physical) }) else {
            return Self::default();
        };
        let listed = |name: &CStr| extensions.iter().any(|e| e.extension_name_as_c_str().ok() == Some(name));
        let (fault_listed, coherent_listed) = (listed(ext::device_fault::NAME), listed(amd::device_coherent_memory::NAME));
        let mut fault = vk::PhysicalDeviceFaultFeaturesEXT::default();
        let mut coherent = vk::PhysicalDeviceCoherentMemoryFeaturesAMD::default();
        let mut features = vk::PhysicalDeviceFeatures2::default();
        if fault_listed {
            features = features.push_next(&mut fault);
        }
        if coherent_listed {
            features = features.push_next(&mut coherent);
        }
        // SAFETY: the instance and the device are Vulkan 1.1 or later
        // (checked above), so the entry point exists; only the structures
        // of listed extensions are chained; they live until this query
        // returns.
        unsafe { instance.get_physical_device_features2(physical, &mut features) };
        Self {
            fault: fault_listed && fault.device_fault == vk::TRUE,
            markers: listed(amd::buffer_marker::NAME),
            coherent: coherent_listed && coherent.device_coherent_memory == vk::TRUE,
        }
    }
}

/// How long a loss wgpu reported waits for Vulkan's own word
/// ([`vulkan_lost`]), on the reader thread, and how often it asks. The
/// lost device is kept meanwhile, beside the one the recovery opens.
pub(super) const LOSS_PROBE_WAIT: std::time::Duration = std::time::Duration::from_secs(2);
/// The wait where nothing is to be read from the device: a lost device
/// that has not said so by then only leaves the pass markers off.
pub(super) const LOSS_PROBE_SHORT: std::time::Duration = std::time::Duration::from_millis(100);
const LOSS_PROBE_STEP: std::time::Duration = std::time::Duration::from_millis(20);

/// Vulkan itself has lost the device of `probe`. On a lost device one call
/// of vkGetFenceStatus may still return any status, repeated calls
/// returning SUCCESS or ERROR_DEVICE_LOST in the end (the Vulkan
/// specification, `vkGetFenceStatus`): the probe, never submitted, says
/// NOT_READY while the device lives, so anything else is a loss, and a
/// NOT_READY is asked again for at most `wait`.
///
/// # Safety
///
/// `probe` is a live fence of `raw`, never submitted.
unsafe fn vulkan_lost(raw: &ash::Device, probe: vk::Fence, wait: std::time::Duration) -> bool {
    let start = std::time::Instant::now();
    loop {
        // SAFETY: the caller's: a live fence of this device, never submitted.
        match unsafe { raw.get_fence_status(probe) } {
            Ok(false) if start.elapsed() < wait => std::thread::sleep(LOSS_PROBE_STEP),
            Ok(false) => return false,
            Ok(true) | Err(vk::Result::ERROR_DEVICE_LOST) => return true,
            // (out of memory: not a word on the loss)
            Err(_) => return false,
        }
    }
}

/// What reads the fault report after a loss: a clone of the device, which
/// keeps it (and its instance) alive until the read is done, and a fence
/// never submitted, whose status says whether Vulkan itself has lost the
/// device. Present only for a device opened with the extension.
pub(super) struct Native {
    owner: wgpu::Device,
    raw: ash::Device,
    loss_probe: vk::Fence,
    fault: ext::device_fault::Device,
}

/// The device was opened with the extension, as its own extension list
/// says, whichever way it opened.
pub(super) fn opened_with(device: &wgpu::Device) -> bool {
    // SAFETY: only the extension list is read, while the device lives.
    unsafe { device.as_hal::<Vulkan>() }.is_some_and(|hal| hal.enabled_device_extensions().contains(&ext::device_fault::NAME))
}

impl Native {
    /// `None` for a device opened without the extension, not Vulkan, or
    /// whose fence could not be made ([`opened_with`] tells them apart).
    pub(super) fn new(device: &wgpu::Device) -> Option<Self> {
        // SAFETY: the handles are copied while the device lives; `owner`
        // keeps it alive as long as they are used.
        let hal = unsafe { device.as_hal::<Vulkan>() }?;
        if !hal.enabled_device_extensions().contains(&ext::device_fault::NAME) {
            return None;
        }
        let instance = hal.shared_instance().raw_instance();
        let raw = hal.raw_device().clone();
        // SAFETY: a fence of this live device, never submitted: its status
        // is ERROR_DEVICE_LOST once Vulkan has lost the device.
        let loss_probe = match unsafe { raw.create_fence(&vk::FenceCreateInfo::default(), None) } {
            Ok(fence) => fence,
            Err(e) => {
                log::warn!("Driver fault report: no fence for it ({e:?}): not read after a loss");
                return None;
            }
        };
        Some(Self {
            owner: device.clone(),
            fault: ext::device_fault::Device::new(instance, &raw),
            raw,
            loss_probe,
        })
    }

    /// Vulkan itself has lost the device ([`vulkan_lost`]).
    pub(super) fn vulkan_lost(&self, wait: std::time::Duration) -> bool {
        // SAFETY: a live fence of this device, never submitted.
        unsafe { vulkan_lost(&self.raw, self.loss_probe, wait) }
    }

    /// Reads the driver's fault report into `report`, its addresses and
    /// texts into `private`. Once, after the first loss, on a thread of its
    /// own (recorder.rs `apart`): nothing waits for it, so a driver stuck
    /// in the call only leaves the report pending. `lost` is Vulkan's word on
    /// the loss, asked once for the pass row and this report alike.
    pub(super) fn collect(&self, lost: bool, report: &mut Report, private: &mut Vec<u8>) {
        // wgpu also calls a device lost for errors of its own; the query
        // is for a device Vulkan lost
        if !lost {
            report.fault = FaultStatus::Unconfirmed;
            return;
        }
        let get = self.fault.fp().get_device_fault_info_ext;
        let mut counts = vk::DeviceFaultCountsEXT::default();
        // SAFETY: the device is lost and was opened with the feature; the
        // first call asks for the counts alone.
        let result = unsafe { get(self.raw.handle(), &mut counts, std::ptr::null_mut()) };
        if result != vk::Result::SUCCESS && result != vk::Result::INCOMPLETE {
            report.fault = FaultStatus::Failed;
            private_error(private, result);
            return;
        }
        let budget = Budget::new(&counts);
        let mut addresses = vec![vk::DeviceFaultAddressInfoEXT::default(); budget.addresses];
        let mut vendors = vec![vk::DeviceFaultVendorInfoEXT::default(); budget.vendors];
        counts.address_info_count = budget.addresses as u32;
        counts.vendor_info_count = budget.vendors as u32;
        // (the vendor's binary dump is not asked for)
        counts.vendor_binary_size = 0;
        let mut info = vk::DeviceFaultInfoEXT {
            p_address_infos: addresses.as_mut_ptr(),
            p_vendor_infos: vendors.as_mut_ptr(),
            ..vk::DeviceFaultInfoEXT::default()
        };
        // SAFETY: the arrays hold the counts given; INCOMPLETE is taken as
        // a cut report, never asked again with larger arrays.
        let result = unsafe { get(self.raw.handle(), &mut counts, &mut info) };
        if result != vk::Result::SUCCESS && result != vk::Result::INCOMPLETE {
            report.fault = FaultStatus::Failed;
            private_error(private, result);
            return;
        }
        let truncated = budget.truncated || result == vk::Result::INCOMPLETE;
        report.addresses = counts.address_info_count.min(budget.addresses as u32);
        report.vendors = counts.vendor_info_count.min(budget.vendors as u32);
        let description = driver_text(&info.description);
        use std::io::Write;
        let _ = writeln!(
            private,
            "Vulkan device fault report (private: not in the crash report)\nresult: {result:?}\ndescription: {description}"
        );
        for address in addresses.iter().take(report.addresses as usize) {
            report.note_address_kind(match address.address_type {
                vk::DeviceFaultAddressTypeEXT::READ_INVALID => 0,
                vk::DeviceFaultAddressTypeEXT::WRITE_INVALID => 1,
                vk::DeviceFaultAddressTypeEXT::EXECUTE_INVALID => 2,
                vk::DeviceFaultAddressTypeEXT::INSTRUCTION_POINTER_UNKNOWN
                | vk::DeviceFaultAddressTypeEXT::INSTRUCTION_POINTER_INVALID
                | vk::DeviceFaultAddressTypeEXT::INSTRUCTION_POINTER_FAULT => 3,
                _ => 4,
            });
            let _ = writeln!(
                private,
                "address: {:?} {:#x}, precision {}",
                address.address_type, address.reported_address, address.address_precision
            );
        }
        for vendor in vendors.iter().take(report.vendors as usize) {
            let _ = writeln!(
                private,
                "vendor: code {:#x}, data {:#x}, {}",
                vendor.vendor_fault_code,
                vendor.vendor_fault_data,
                driver_text(&vendor.description)
            );
        }
        report.fault = if truncated {
            FaultStatus::Truncated
        } else if report.addresses == 0 && report.vendors == 0 && description.is_empty() {
            FaultStatus::NoDetail
        } else {
            FaultStatus::Collected
        };
    }
}

impl Drop for Native {
    fn drop(&mut self) {
        // SAFETY: the fence is this device's, never submitted, and dropped
        // before `owner` lets the device go.
        unsafe { self.raw.destroy_fence(self.loss_probe, None) };
        let _ = &self.owner;
    }
}

/// Asks Vulkan about a loss for a device with neither the fault report nor
/// the markers, whose own fences do it otherwise.
pub(super) struct Probe {
    owner: wgpu::Device,
    raw: ash::Device,
    loss_probe: vk::Fence,
}

impl Probe {
    /// `None` for a device that is not Vulkan, or whose fence could not be
    /// made: its loss is then never confirmed.
    pub(super) fn new(device: &wgpu::Device) -> Option<Self> {
        // SAFETY: the handle is copied while the device lives; `owner`
        // keeps it alive as long as it is used.
        let raw = unsafe { device.as_hal::<Vulkan>() }?.raw_device().clone();
        // SAFETY: a fence of this live device, never submitted.
        let loss_probe = unsafe { raw.create_fence(&vk::FenceCreateInfo::default(), None) }.ok()?;
        Some(Self {
            owner: device.clone(),
            raw,
            loss_probe,
        })
    }

    /// Vulkan itself has lost the device ([`vulkan_lost`]).
    pub(super) fn vulkan_lost(&self, wait: std::time::Duration) -> bool {
        // SAFETY: a live fence of this device, never submitted.
        unsafe { vulkan_lost(&self.raw, self.loss_probe, wait) }
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        // SAFETY: the fence is this device's, never submitted, and dropped
        // before `owner` lets the device go.
        unsafe { self.raw.destroy_fence(self.loss_probe, None) };
        let _ = &self.owner;
    }
}

/// The pass markers: one word per pass of the frame (model.rs `PASSES`),
/// which the GPU sets to the frame's number as it finishes that pass
/// (`VK_AMD_buffer_marker`, at the bottom of the pipe), read once after a
/// loss. The buffer is in the host's memory, a reset being able to wipe
/// video memory, and device-coherent where the device opened with it, a
/// hang being able to keep the last writes in the GPU's caches. From
/// KanikaBreed's breadcrumbs (#2649), with one word a pass and no ring.
pub(super) struct Markers {
    owner: wgpu::Device,
    raw: ash::Device,
    amd: amd::buffer_marker::Device,
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    /// The buffer's words, mapped for the device's life (an address, so
    /// that the recorder crosses threads).
    mapped: usize,
    /// Never submitted: its status says whether Vulkan lost the device, the
    /// fault report's own check, with or without the fault report.
    loss_probe: vk::Fence,
}

impl Markers {
    /// `None` for a device opened without `VK_AMD_buffer_marker`, or not
    /// Vulkan, or whose buffer could not be made (said in the log).
    pub(super) fn new(device: &wgpu::Device) -> Option<Self> {
        // SAFETY: the handles are copied while the device lives; `owner`
        // keeps it alive as long as they are used.
        let hal = unsafe { device.as_hal::<Vulkan>() }?;
        let enabled = hal.enabled_device_extensions();
        if !enabled.contains(&amd::buffer_marker::NAME) {
            return None;
        }
        // device-coherent types are only allowed with their feature, which
        // the device asks for with the extension (Plan::add)
        let coherent = enabled.contains(&amd::device_coherent_memory::NAME);
        let instance = hal.shared_instance().raw_instance();
        let raw = hal.raw_device().clone();
        let mut markers = Self {
            owner: device.clone(),
            amd: amd::buffer_marker::Device::new(instance, &raw),
            raw,
            buffer: vk::Buffer::null(),
            memory: vk::DeviceMemory::null(),
            mapped: 0,
            loss_probe: vk::Fence::null(),
        };
        // SAFETY: the physical device belongs to this live instance.
        let properties = unsafe { instance.get_physical_device_memory_properties(hal.raw_physical_device()) };
        // SAFETY: a buffer of this device for the markers alone, never
        // known to wgpu; what is made is destroyed by Drop if a later step
        // fails.
        if let Err(e) = unsafe { markers.allocate(&properties, coherent) } {
            log::warn!("GPU pass markers: no buffer for them ({e:?}): off");
            return None;
        }
        Some(markers)
    }

    /// # Safety
    /// `properties` are the device's; called once, from `new`.
    unsafe fn allocate(&mut self, properties: &vk::PhysicalDeviceMemoryProperties, coherent: bool) -> Result<(), vk::Result> {
        let size = (PASS_COUNT * 4) as u64;
        // SAFETY: (the caller's)
        unsafe {
            self.loss_probe = self.raw.create_fence(&vk::FenceCreateInfo::default(), None)?;
            self.buffer = self.raw.create_buffer(
                &vk::BufferCreateInfo::default()
                    .size(size)
                    .usage(vk::BufferUsageFlags::TRANSFER_DST)
                    .sharing_mode(vk::SharingMode::EXCLUSIVE),
                None,
            )?;
            let requirements = self.raw.get_buffer_memory_requirements(self.buffer);
            let memory_type =
                marker_memory(properties, requirements.memory_type_bits, coherent).ok_or(vk::Result::ERROR_FEATURE_NOT_PRESENT)?;
            self.memory = self.raw.allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(requirements.size)
                    .memory_type_index(memory_type),
                None,
            )?;
            self.raw.bind_buffer_memory(self.buffer, self.memory, 0)?;
            self.mapped = self.raw.map_memory(self.memory, 0, size, vk::MemoryMapFlags::empty())? as usize;
            // before any GPU access; coherent memory needs no flush
            std::ptr::write_bytes(self.mapped as *mut u32, 0, PASS_COUNT);
        }
        Ok(())
    }

    /// Records into `encoder`, which holds nothing else: the GPU writes
    /// `frame` into the word of `pass` once every command before it has
    /// finished.
    pub(super) fn record(&self, encoder: &mut wgpu::CommandEncoder, pass: usize, frame: u32) {
        if pass >= PASS_COUNT {
            return;
        }
        // SAFETY: an encoder of this device with no wgpu command in it
        // (wgpu refuses both in one encoder); only this buffer, which wgpu
        // does not know, is written, at a word inside it.
        unsafe {
            encoder.as_hal_mut::<Vulkan, _, _>(|hal| {
                if let Some(hal) = hal {
                    self.amd.cmd_write_buffer_marker(
                        hal.raw_handle(),
                        vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                        self.buffer,
                        (pass * 4) as u64,
                        frame,
                    );
                }
            });
        }
    }

    /// Vulkan lost the device ([`vulkan_lost`]; wgpu also calls a device
    /// lost for errors of its own, the GPU still running then).
    pub(super) fn device_lost(&self, wait: std::time::Duration) -> bool {
        // SAFETY: a live fence of this device, never submitted.
        unsafe { vulkan_lost(&self.raw, self.loss_probe, wait) }
    }

    /// The words as the GPU left them. After a loss only: Vulkan leaves
    /// their values undefined, which the reader checks
    /// (model.rs `pass_at_loss`).
    pub(super) fn words(&self) -> [u32; PASS_COUNT] {
        // SAFETY: mapped for the life of `self`, PASS_COUNT words; read
        // once the GPU has stopped writing them.
        std::array::from_fn(|i| unsafe { (self.mapped as *const u32).add(i).read_volatile() })
    }

    /// An encoder for one marker, or (`label`) for the frame's work after
    /// one.
    pub(super) fn encoder(&self, label: &str) -> wgpu::CommandEncoder {
        self.owner
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some(label) })
    }
}

/// The label of a marker's own encoder.
pub(super) const MARKER_LABEL: &str = "GPU pass marker";

impl Drop for Markers {
    fn drop(&mut self) {
        // SAFETY: the fence, buffer and memory are this device's, no
        // longer used by the GPU (each submitted frame holds the recorder
        // until the GPU is through it, FrameMarkers::submitted), and dropped
        // before `owner` lets the device go.
        unsafe {
            if self.mapped != 0 {
                self.raw.unmap_memory(self.memory);
            }
            if self.buffer != vk::Buffer::null() {
                self.raw.destroy_buffer(self.buffer, None);
            }
            if self.memory != vk::DeviceMemory::null() {
                self.raw.free_memory(self.memory, None);
            }
            if self.loss_probe != vk::Fence::null() {
                self.raw.destroy_fence(self.loss_probe, None);
            }
        }
        let _ = &self.owner;
    }
}

/// The memory type of the markers' buffer: host-visible and coherent;
/// first in the host's memory (a reset can wipe video memory, amdgpu's
/// "VRAM is lost"), then device-coherent, if `coherent` allows it.
fn marker_memory(properties: &vk::PhysicalDeviceMemoryProperties, allowed: u32, coherent: bool) -> Option<u32> {
    let wanted = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
    properties
        .memory_types
        .iter()
        .take(properties.memory_type_count as usize)
        .enumerate()
        .filter(|(i, m)| allowed & (1 << i) != 0 && m.property_flags.contains(wanted))
        .filter(|(_, m)| coherent || !m.property_flags.contains(vk::MemoryPropertyFlags::DEVICE_COHERENT_AMD))
        .max_by_key(|(_, m)| {
            (
                !m.property_flags.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL),
                m.property_flags.contains(vk::MemoryPropertyFlags::DEVICE_COHERENT_AMD),
            )
        })
        .map(|(i, _)| i as u32)
}

/// The arrays read, held to [`MAX_ADDRESSES`] and [`MAX_VENDORS`] whatever
/// counts the driver gives.
struct Budget {
    addresses: usize,
    vendors: usize,
    truncated: bool,
}

impl Budget {
    fn new(counts: &vk::DeviceFaultCountsEXT<'_>) -> Self {
        let addresses = counts.address_info_count.min(MAX_ADDRESSES);
        let vendors = counts.vendor_info_count.min(MAX_VENDORS);
        Self {
            addresses: addresses as usize,
            vendors: vendors as usize,
            truncated: counts.address_info_count > addresses || counts.vendor_info_count > vendors,
        }
    }
}

fn private_error(private: &mut Vec<u8>, result: vk::Result) {
    use std::io::Write;
    let _ = writeln!(private, "Vulkan device fault report: the query failed ({result:?})");
}

/// A fixed-size C string of the driver's, up to its first NUL.
fn driver_text(chars: &[std::ffi::c_char]) -> String {
    let bytes: Vec<u8> = chars.iter().take_while(|&&c| c != 0).map(|&c| c as u8).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fault_arrays_stay_within_the_budget_whatever_the_driver_counts() {
        let counts = vk::DeviceFaultCountsEXT {
            address_info_count: u32::MAX,
            vendor_info_count: u32::MAX,
            vendor_binary_size: u64::MAX,
            ..Default::default()
        };
        let budget = Budget::new(&counts);
        assert!(budget.truncated);
        assert_eq!((budget.addresses, budget.vendors), (1024, 256));
        assert!(!Budget::new(&vk::DeviceFaultCountsEXT::default()).truncated);
    }

    #[test]
    fn the_fault_extension_is_added_once_and_only_when_enabled() {
        let plan = Plan::choose(true, false);
        let mut names = vec![ash::khr::swapchain::NAME];
        plan.extensions(&mut names);
        plan.extensions(&mut names);
        assert_eq!(names, [ash::khr::swapchain::NAME, ext::device_fault::NAME]);
        assert_eq!(plan.feature().device_fault, vk::TRUE);
        assert_eq!(plan.feature().device_fault_vendor_binary, vk::FALSE);
        // AURORA_GPU_DEVICE_FAULT=0, or not offered: nothing added
        for plan in [Plan::choose(true, true), Plan::choose(false, false)] {
            let mut names = vec![ash::khr::swapchain::NAME];
            plan.extensions(&mut names);
            assert_eq!(names, [ash::khr::swapchain::NAME]);
            assert_eq!(plan.feature().device_fault, vk::FALSE);
        }
        let mut refused = plan;
        refused.disable();
        assert!(refused.offered && !refused.enabled);
    }

    #[test]
    fn a_device_refused_with_the_fault_report_is_asked_again_without_it_alone() {
        // refused with it: once more without, nothing else changed
        let mut plan = Plan::choose(true, false);
        let mut asked = Vec::new();
        let opened = plan.or_without(|p| {
            asked.push(p.enabled);
            if p.enabled { Err("refused") } else { Ok(()) }
        });
        assert_eq!((opened, asked), (Ok(()), vec![true, false]));
        assert!(plan.offered && !plan.enabled);
        // opened with it: asked once, still asked for
        let mut plan = Plan::choose(true, false);
        let mut calls = 0;
        assert_eq!(
            plan.or_without(|_| {
                calls += 1;
                Ok::<_, &str>(())
            }),
            Ok(())
        );
        assert!(calls == 1 && plan.enabled);
        // refused without it (not offered): no second try, the error kept
        let mut plan = Plan::choose(false, false);
        let mut calls = 0;
        assert_eq!(
            plan.or_without(|_| {
                calls += 1;
                Err::<(), _>("refused")
            }),
            Err("refused")
        );
        assert_eq!(calls, 1);
    }

    #[test]
    #[ignore = "needs a Vulkan GPU offering VK_EXT_device_fault; loses no device"]
    fn an_offered_fault_report_is_asked_for_and_found_on_the_device() {
        let _guard = crate::test_gpu::lock();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("Vulkan GPU");
        let plan = Plan::query(&adapter);
        assert!(plan.offered, "this GPU must offer VK_EXT_device_fault");
        let (device, _queue) = open(&adapter, &wgpu::DeviceDescriptor::default(), &plan).expect("device");
        assert!(Native::new(&device).is_some(), "the device opened with the extension");
        // and without it when it is not asked for
        let mut off = plan;
        off.disable();
        let (device, _queue) = open(&adapter, &wgpu::DeviceDescriptor::default(), &off).expect("device");
        assert!(Native::new(&device).is_none(), "the device opened without the extension");
    }

    #[test]
    fn the_markers_are_asked_for_only_when_set_and_offered_and_given_up_with_the_fault_report() {
        let fault = Plan::choose(true, false);
        assert!(!fault.markers && fault.asks());
        // set, offered: the extension, and device-coherent memory where offered
        let on = fault.with_markers(true, true, true);
        assert!(on.markers && on.coherent);
        let mut names = vec![ash::khr::swapchain::NAME];
        let mut info = vk::DeviceCreateInfo::default();
        let mut features = on.features();
        on.add(&mut names, &mut info, &mut features);
        assert_eq!(
            names,
            [
                ash::khr::swapchain::NAME,
                ext::device_fault::NAME,
                amd::buffer_marker::NAME,
                amd::device_coherent_memory::NAME
            ]
        );
        assert_eq!(features.coherent.device_coherent_memory, vk::TRUE);
        // set, not offered; offered, not set: nothing
        for plan in [fault.with_markers(true, false, true), fault.with_markers(false, true, true)] {
            assert!(!plan.markers && !plan.coherent);
        }
        // the markers alone ask for something, and are given up on refusal
        let mut alone = Plan::choose(false, false).with_markers(true, true, false);
        assert!(alone.asks() && !alone.coherent);
        let mut asked = Vec::new();
        let opened = alone.or_without(|p| {
            asked.push(p.markers);
            if p.markers { Err("refused") } else { Ok(()) }
        });
        assert_eq!((opened, asked), (Ok(()), vec![true, false]));
        assert!(alone.markers_asked && alone.markers_offered && !alone.asks());
    }

    /// A driver that opens with everything but the geometry's queue keeps its
    /// fault report, and one that refuses that too opens all the same.
    #[test]
    fn the_geometrys_queue_is_given_up_before_the_fault_report() {
        let all = Plan {
            geometry: Some(crate::geometry_memory::Binding::for_tests()),
            ..Plan::choose(true, false)
        };
        let mut plan = all;
        let mut asked = Vec::new();
        let opened = plan.or_without(|p| {
            asked.push((p.geometry.is_some(), p.enabled));
            if p.geometry.is_some() { Err("refused") } else { Ok(()) }
        });
        assert_eq!((opened, asked), (Ok(()), vec![(true, true), (false, true)]));
        let mut plan = all;
        let opened = plan.or_without(|p| if p.asks() { Err("refused") } else { Ok(()) });
        assert!(opened.is_ok() && plan.offered && !plan.enabled);
        // for the way that has no place for it, and nothing else given up
        let mut xr = all;
        xr.without_geometry();
        assert_eq!(xr, Plan::choose(true, false));
    }

    #[test]
    fn the_markers_memory_is_on_the_host_side_and_device_coherent_only_when_allowed() {
        let mut properties = vk::PhysicalDeviceMemoryProperties {
            memory_type_count: 4,
            ..Default::default()
        };
        let host = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        properties.memory_types[0].property_flags = vk::MemoryPropertyFlags::DEVICE_LOCAL;
        properties.memory_types[1].property_flags = host | vk::MemoryPropertyFlags::DEVICE_LOCAL;
        properties.memory_types[2].property_flags = host;
        properties.memory_types[3].property_flags = host | vk::MemoryPropertyFlags::DEVICE_COHERENT_AMD;
        assert_eq!(marker_memory(&properties, 0b1111, true), Some(3));
        assert_eq!(marker_memory(&properties, 0b1111, false), Some(2));
        assert_eq!(marker_memory(&properties, 0b0011, false), Some(1));
        assert_eq!(marker_memory(&properties, 0b0001, true), None);
    }

    #[test]
    #[ignore = "needs a Vulkan GPU offering VK_AMD_buffer_marker; loses no device"]
    fn every_gpu_offering_the_markers_opens_with_them_and_writes_them_in_order() {
        let _guard = crate::test_gpu::lock();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let mut tested = 0;
        for adapter in pollster::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN)) {
            let name = adapter.get_info().name;
            let offers = Offers::of(&adapter);
            if !offers.markers || adapter.get_info().device_type == wgpu::DeviceType::Cpu {
                continue;
            }
            let plan = Plan::choose(offers.fault, false).with_markers(true, true, offers.coherent);
            let (device, queue) = open(&adapter, &wgpu::DeviceDescriptor::default(), &plan).expect("device");
            let markers = Markers::new(&device).expect("the device opened with the markers");
            // the first three passes of frame 41, then frame 42's first two
            for (pass, frame) in [(0, 41), (1, 41), (2, 41), (0, 42), (1, 42)] {
                let mut encoder = markers.encoder(MARKER_LABEL);
                markers.record(&mut encoder, pass, frame);
                queue.submit([encoder.finish()]);
            }
            device.poll(wgpu::PollType::wait_indefinitely()).expect("GPU completion");
            let words = markers.words();
            assert_eq!(&words[..4], &[42, 42, 41, 0], "{name}");
            // a running device is never read as lost
            assert!(!markers.device_lost(LOSS_PROBE_WAIT), "{name}");
            assert_eq!(
                super::super::model::pass_at_loss(&words, 42),
                (super::super::model::MarkerStatus::InPass, 2),
                "{name}"
            );
            eprintln!("{name}: markers written (device-coherent memory: {})", plan.coherent);
            tested += 1;
        }
        assert!(tested > 0, "no GPU here offers VK_AMD_buffer_marker");
    }

    #[test]
    fn driver_text_ends_at_its_nul() {
        let mut chars = [0 as std::ffi::c_char; 8];
        for (c, b) in chars.iter_mut().zip(b"hang") {
            *c = *b as std::ffi::c_char;
        }
        assert_eq!(driver_text(&chars), "hang");
        assert_eq!(driver_text(&[0; 4]), "");
    }
}
