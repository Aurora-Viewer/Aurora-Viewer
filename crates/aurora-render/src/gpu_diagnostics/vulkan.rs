//! `VK_EXT_device_fault`: asked for when the device is created, on every
//! way it opens (main_thread.rs `open_device`, dlss.rs, frame_gen_present.rs,
//! xr_device.rs), and read once after a loss. Nothing is removed from what
//! wgpu or those paths ask for.
use super::model::{FaultStatus, MAX_ADDRESSES, MAX_VENDORS, Report};
use ash::{ext, vk};
use std::ffi::CStr;
use wgpu::hal::api::Vulkan;

/// Whether the device is asked for the driver's fault report.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Plan {
    /// The driver offers the extension and its `deviceFault` feature.
    pub(crate) offered: bool,
    /// The device is asked for it: offered, and not `AURORA_GPU_DEVICE_FAULT=0`.
    pub(crate) enabled: bool,
}

impl Plan {
    /// What `adapter` offers; nothing on an adapter that is not Vulkan.
    pub(crate) fn query(adapter: &wgpu::Adapter) -> Self {
        let off = std::env::var("AURORA_GPU_DEVICE_FAULT").is_ok_and(|v| v.trim() == "0");
        Self::choose(offered(adapter), off)
    }

    fn choose(offered: bool, off: bool) -> Self {
        Self {
            offered,
            enabled: offered && !off,
        }
    }

    /// Not asked for: the device did not open with it.
    pub(crate) fn disable(&mut self) {
        self.enabled = false;
    }

    /// `open` with the fault report while it is asked for; refused with
    /// it, once more without (the plan then says so), so that nothing else
    /// the device was asked for is given up for it.
    pub(crate) fn or_without<T, E: std::fmt::Display>(&mut self, mut open: impl FnMut(&Self) -> Result<T, E>) -> Result<T, E> {
        match open(self) {
            Err(e) if self.enabled => {
                self.refused(&e);
                open(self)
            }
            opened => opened,
        }
    }

    /// The device did not open with it (`e`): not asked for again, and the
    /// log says why.
    pub(crate) fn refused(&mut self, e: &dyn std::fmt::Display) {
        log::warn!("the GPU device does not open with the driver's fault report ({e}): asked again without it");
        self.disable();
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

    /// In a wgpu-hal `open_with_callback` callback: the extension and its
    /// `feature` ([`Plan::feature`], kept by the caller until the device
    /// is created), when enabled.
    pub(crate) fn add<'p>(
        &self,
        extensions: &mut Vec<&'static CStr>,
        create_info: &mut vk::DeviceCreateInfo<'p>,
        feature: &'p mut vk::PhysicalDeviceFaultFeaturesEXT<'static>,
    ) {
        if !self.enabled {
            return;
        }
        self.extensions(extensions);
        let info = std::mem::take(create_info);
        *create_info = info.push_next(feature);
    }
}

/// The device opened the usual way, with the fault report when `plan`
/// asks for it (wgpu's own `request_device` knows nothing of it).
pub(crate) fn open(
    adapter: &wgpu::Adapter,
    descriptor: &wgpu::DeviceDescriptor<'_>,
    plan: &Plan,
) -> Result<(wgpu::Device, wgpu::Queue), String> {
    if !plan.enabled {
        return pollster::block_on(adapter.request_device(descriptor)).map_err(|e| e.to_string());
    }
    let mut feature = plan.feature();
    // SAFETY: the hal adapter is used while `adapter` lives.
    let hal = unsafe { adapter.as_hal::<Vulkan>() }.ok_or("not a Vulkan adapter")?;
    // a refusal is wgpu-hal's panic, taken as the error (super::refusal_as_error)
    // SAFETY: features, limits and hints are the descriptor's, as wgpu's
    // own `request_device` passes them; the callback only adds an
    // extension and a feature the adapter offers, the feature outliving
    // the call.
    let opened = super::refusal_as_error(true, || unsafe {
        hal.open_with_callback(
            descriptor.required_features,
            &descriptor.required_limits,
            &descriptor.memory_hints,
            Some(Box::new(|args| plan.add(args.extensions, args.create_info, &mut feature))),
        )
    })?;
    drop(hal);
    // SAFETY: opened from this adapter with the descriptor's features.
    unsafe { adapter.create_device_from_hal::<Vulkan>(opened, descriptor) }.map_err(|e| e.to_string())
}

/// The adapter lists `VK_EXT_device_fault` and its `deviceFault` feature.
fn offered(adapter: &wgpu::Adapter) -> bool {
    // SAFETY: the hal adapter is only read, while `adapter` lives.
    let Some(hal) = (unsafe { adapter.as_hal::<Vulkan>() }) else {
        return false;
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
        return false;
    }
    // SAFETY: as above.
    let listed = unsafe { instance.enumerate_device_extension_properties(physical) }.is_ok_and(|extensions| {
        extensions
            .iter()
            .any(|e| e.extension_name_as_c_str().ok() == Some(ext::device_fault::NAME))
    });
    if !listed {
        return false;
    }
    let mut fault = vk::PhysicalDeviceFaultFeaturesEXT::default();
    let mut features = vk::PhysicalDeviceFeatures2::default().push_next(&mut fault);
    // SAFETY: the instance and the device are Vulkan 1.1 or later (checked
    // above), so the entry point exists; the extension is listed, so its
    // structure may be chained; it lives until this query returns.
    unsafe { instance.get_physical_device_features2(physical, &mut features) };
    fault.device_fault == vk::TRUE
}

/// How long a loss wgpu reported waits for Vulkan's own word
/// ([`Native::vulkan_lost`]), on the reader thread, and how often it asks.
const LOSS_PROBE_WAIT: std::time::Duration = std::time::Duration::from_secs(2);
const LOSS_PROBE_STEP: std::time::Duration = std::time::Duration::from_millis(20);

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

    /// Vulkan itself has lost the device. On a lost device one call of
    /// vkGetFenceStatus may still return any status, repeated calls
    /// returning SUCCESS or ERROR_DEVICE_LOST in the end (the Vulkan
    /// specification, `vkGetFenceStatus`): the probe, never submitted,
    /// says NOT_READY while the device lives, so anything else is a loss,
    /// and a NOT_READY is asked again for at most [`LOSS_PROBE_WAIT`].
    fn vulkan_lost(&self) -> bool {
        let start = std::time::Instant::now();
        loop {
            // SAFETY: a live fence of this device, never submitted.
            match unsafe { self.raw.get_fence_status(self.loss_probe) } {
                Ok(false) if start.elapsed() < LOSS_PROBE_WAIT => std::thread::sleep(LOSS_PROBE_STEP),
                Ok(false) => return false,
                Ok(true) | Err(vk::Result::ERROR_DEVICE_LOST) => return true,
                // (out of memory: not a word on the loss)
                Err(_) => return false,
            }
        }
    }

    /// Reads the driver's fault report into `report`, its addresses and
    /// texts into `private`. Once, after the first loss, on the reader
    /// thread (recorder.rs): nothing waits for it, so a driver stuck in
    /// the call only leaves the report pending.
    pub(super) fn collect(&self, report: &mut Report, private: &mut Vec<u8>) {
        // wgpu also calls a device lost for errors of its own; the query
        // is for a device Vulkan lost
        if !self.vulkan_lost() {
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
    fn driver_text_ends_at_its_nul() {
        let mut chars = [0 as std::ffi::c_char; 8];
        for (c, b) in chars.iter_mut().zip(b"hang") {
            *c = *b as std::ffi::c_char;
        }
        assert_eq!(driver_text(&chars), "hang");
        assert_eq!(driver_text(&[0; 4]), "");
    }
}
