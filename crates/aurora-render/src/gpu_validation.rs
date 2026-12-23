//! `AURORA_GPU_VALIDATION` on the Vulkan instance the viewer makes itself,
//! outside wgpu-hal, for the VR runtime (`xr_device.rs`; not when it is made
//! through Streamline for DLSS on Windows, whose own messenger crashes on the
//! layer's messages, see `dlss.rs`). wgpu-hal sets the
//! Khronos layer up on its own instances only, and its message logger cannot
//! be handed to `Instance::from_raw` from outside (its fields are private).
//! So this instance asks for the same layer and validation features as its
//! `init_with_callback`, and logs the layer's messages through a messenger of
//! its own, worded as wgpu-hal words them (wgpu-hal `vulkan/instance.rs`),
//! so the log reads the same whichever instance the device came from.

use std::ffi::{CStr, c_char, c_void};

use ash::{ext, vk};

const LAYER: &CStr = c"VK_LAYER_KHRONOS_validation";

/// What validation adds to an instance made outside wgpu-hal: the layer,
/// and the validation features the layer offers (wgpu-hal's choice).
pub(crate) struct Validation {
    features: Vec<vk::ValidationFeatureEnableEXT>,
    /// On the heap, where the messengers' callback finds it: the one chained
    /// on the create info, then the instance's own (wgpu-hal does the same)
    muted: Box<Muted>,
}

impl Validation {
    /// `None` unless the instance flags ask for validation and the loader
    /// of `entry` has the layer: the instance is then made as without it.
    pub(crate) fn wanted(entry: &ash::Entry, flags: wgpu::InstanceFlags) -> Option<Self> {
        let gpu = flags.contains(wgpu::InstanceFlags::GPU_BASED_VALIDATION);
        if !flags.contains(wgpu::InstanceFlags::VALIDATION) && !gpu {
            return None;
        }
        // SAFETY: queries of the loader, which `entry` holds
        let layers = unsafe { entry.enumerate_instance_layer_properties() }.ok()?;
        let layer = layers.iter().find(|l| l.layer_name_as_c_str() == Ok(LAYER))?;
        let offered = unsafe { entry.enumerate_instance_extension_properties(Some(LAYER)) }.is_ok_and(|names| {
            names
                .iter()
                .any(|e| e.extension_name_as_c_str() == Ok(ext::validation_features::NAME))
        });
        Some(Self {
            features: features(offered, gpu),
            muted: Box::new(Muted {
                // (wgpu-hal: these layer versions call a label begun in one
                // command buffer and ended in another an error)
                label_range: layer.description_as_c_str() == Ok(c"Khronos Validation Layer")
                    && (vk::make_api_version(0, 1, 3, 240)..=vk::make_api_version(0, 1, 3, 250)).contains(&layer.spec_version),
                obs: layers.iter().any(|l| l.layer_name_as_c_str() == Ok(c"VK_LAYER_OBS_HOOK")),
            }),
        })
    }

    /// The layer's name, for `enabled_layer_names`.
    pub(crate) fn layers(&self) -> Vec<*const c_char> {
        vec![LAYER.as_ptr()]
    }

    /// The validation features to chain on the create info, if the layer
    /// offers any.
    pub(crate) fn features(&self) -> Option<vk::ValidationFeaturesEXT<'_>> {
        (!self.features.is_empty()).then(|| vk::ValidationFeaturesEXT::default().enabled_validation_features(&self.features))
    }

    /// The layer's extension to enable beside the others when
    /// [`features`](Self::features) are chained: Vulkan wants it listed
    /// (VUID-VkInstanceCreateInfo-pNext-10243). wgpu-hal's own list never has it.
    pub(crate) fn extension(&self) -> Option<&'static CStr> {
        (!self.features.is_empty()).then_some(ext::validation_features::NAME)
    }

    /// The messenger to chain on the create info of an instance made with
    /// `extensions`, so that the layer's messages while the instance is made
    /// and destroyed reach the log too (wgpu-hal chains one). `None` without
    /// `VK_EXT_debug_utils` among them.
    pub(crate) fn messenger_info(&self, extensions: &[&CStr]) -> Option<vk::DebugUtilsMessengerCreateInfoEXT<'static>> {
        extensions.contains(&ext::debug_utils::NAME).then(|| {
            vk::DebugUtilsMessengerCreateInfoEXT::default()
                .message_severity(severity(log::max_level()))
                .message_type(
                    vk::DebugUtilsMessageTypeFlagsEXT::GENERAL
                        | vk::DebugUtilsMessageTypeFlagsEXT::VALIDATION
                        | vk::DebugUtilsMessageTypeFlagsEXT::PERFORMANCE,
                )
                .user_data(std::ptr::from_ref::<Muted>(&self.muted).cast_mut().cast())
                .pfn_user_callback(Some(logged))
        })
    }

    /// The messenger that logs the layer's messages for `instance`, made
    /// from `entry` with `extensions`, and keeps what the messengers'
    /// callback reads alive until the instance is destroyed. `None`, said in
    /// the log, without `VK_EXT_debug_utils` among them (wgpu-hal's desired
    /// extensions have it under validation when the loader offers it): the
    /// layer then writes to the standard output instead.
    ///
    /// # Safety
    ///
    /// `instance` is live, made from `entry` with this validation and
    /// `extensions`, and destroyed only through the returned messenger's
    /// [`Messenger::drop_callback`].
    pub(crate) unsafe fn messenger(self, entry: &ash::Entry, instance: &ash::Instance, extensions: &[&CStr]) -> Option<Messenger> {
        let Some(info) = self.messenger_info(extensions) else {
            log::warn!("AURORA_GPU_VALIDATION: no VK_EXT_debug_utils, so the validation layer's messages are not in the log");
            return None;
        };
        let utils = ext::debug_utils::Instance::new(entry, instance);
        // SAFETY: the create info lives through the call; `muted` is on the
        // heap, owned by the messenger until after the instance is destroyed
        let raw = match unsafe { utils.create_debug_utils_messenger(&info, None) } {
            Ok(raw) => Some(raw),
            Err(e) => {
                log::warn!("AURORA_GPU_VALIDATION: the validation layer's messages could not be routed to the log ({e})");
                None
            }
        };
        Some(Messenger {
            entry: entry.clone(),
            utils,
            raw,
            muted: self.muted,
        })
    }
}

/// The features wgpu-hal asks of the layer: its synchronization checks
/// whenever it offers VK_EXT_validation_features, its GPU-assisted ones too
/// for `gpu`.
fn features(offered: bool, gpu: bool) -> Vec<vk::ValidationFeatureEnableEXT> {
    let mut features = Vec::new();
    if offered {
        features.push(vk::ValidationFeatureEnableEXT::SYNCHRONIZATION_VALIDATION);
        if gpu {
            features.push(vk::ValidationFeatureEnableEXT::GPU_ASSISTED);
            features.push(vk::ValidationFeatureEnableEXT::GPU_ASSISTED_RESERVE_BINDING_SLOT);
        }
    }
    features
}

/// The severities asked for: errors always (Vulkan wants one), the others
/// as far as the log shows them (wgpu-hal's rule).
fn severity(level: log::LevelFilter) -> vk::DebugUtilsMessageSeverityFlagsEXT {
    let mut severity = vk::DebugUtilsMessageSeverityFlagsEXT::ERROR;
    if level >= log::LevelFilter::Debug {
        severity |= vk::DebugUtilsMessageSeverityFlagsEXT::VERBOSE;
    }
    if level >= log::LevelFilter::Info {
        severity |= vk::DebugUtilsMessageSeverityFlagsEXT::INFO;
    }
    if level >= log::LevelFilter::Warn {
        severity |= vk::DebugUtilsMessageSeverityFlagsEXT::WARNING;
    }
    severity
}

/// What the layer of this instance says wrongly, as wgpu-hal mutes it.
struct Muted {
    /// A layer version of the label false positive.
    label_range: bool,
    /// OBS's capture layer is loaded.
    obs: bool,
}

/// The layer's messenger on an instance made outside wgpu-hal.
pub(crate) struct Messenger {
    /// The loader, kept until the instance is destroyed: wgpu-hal drops its
    /// own copy before it calls the drop callback
    entry: ash::Entry,
    utils: ext::debug_utils::Instance,
    raw: Option<vk::DebugUtilsMessengerEXT>,
    muted: Box<Muted>,
}

impl Messenger {
    /// wgpu-hal's drop callback for `instance`, which then no longer
    /// destroys it: the messenger first, as Vulkan asks, then the instance.
    pub(crate) fn drop_callback(self, instance: ash::Instance) -> wgpu::hal::DropCallback {
        Box::new(move || {
            // SAFETY: wgpu-hal calls this once, after its last use of the
            // instance (`DropGuard`, dropped with the instance's shared
            // state); the messenger is this instance's, and `entry` keeps
            // the loader both came from. The messenger chained on the
            // create info may still call back while the instance is
            // destroyed, so `muted` goes after it
            unsafe {
                if let Some(raw) = self.raw {
                    self.utils.destroy_debug_utils_messenger(raw, None);
                }
                instance.destroy_instance(None);
            }
            drop(self.muted);
            drop(self.entry);
        })
    }
}

/// Whether wgpu-hal mutes this message (its `debug_utils_messenger_callback`,
/// with its reasons).
fn muted(id: i32, muted: &Muted) -> bool {
    // VUID-vkCmdEndDebugUtilsLabelEXT-commandBuffer-01912, on layers
    // 1.3.240 to 1.3.250 (KhronosGroup/Vulkan-ValidationLayers#5671)
    const LABEL_RANGE: i32 = 0x56146426;
    // VUID-VkSwapchainCreateInfoKHR-pNext-07781: racing a resize
    const SWAPCHAIN_EXTENT: i32 = 0x4c8929c1;
    // VUID-VkRenderPassBeginInfo-framebuffer-04627: OBS's layer
    // (obsproject/obs-studio#9353)
    const OBS_FRAMEBUFFER: i32 = 0x45125641;
    // VUID-vkCmdCopyImageToBuffer-pRegions-00184 (KhronosGroup/Vulkan-ValidationLayers#9276)
    const COPY_REGIONS: i32 = 0x45ef177c;
    // VUID-StandaloneSpirv-None-10684 (gfx-rs/wgpu#7696)
    const SPIRV_10684: i32 = 0xb210f7c2_u32 as i32;
    match id {
        LABEL_RANGE => muted.label_range,
        OBS_FRAMEBUFFER => muted.obs,
        SWAPCHAIN_EXTENT | COPY_REGIONS | SPIRV_10684 => true,
        _ => false,
    }
}

/// The log level of a message's severity (wgpu-hal's: the layer's
/// information down to debug).
fn level(severity: vk::DebugUtilsMessageSeverityFlagsEXT) -> log::Level {
    match severity {
        vk::DebugUtilsMessageSeverityFlagsEXT::VERBOSE => log::Level::Trace,
        vk::DebugUtilsMessageSeverityFlagsEXT::INFO => log::Level::Debug,
        vk::DebugUtilsMessageSeverityFlagsEXT::ERROR => log::Level::Error,
        _ => log::Level::Warn,
    }
}

/// A string of the layer's, as text ("" when there is none).
fn text(s: Option<&CStr>) -> String {
    s.map_or_else(String::new, |s| s.to_string_lossy().into_owned())
}

/// The messenger's callback: the layer's message to the log, as wgpu-hal
/// writes it (`VALIDATION [VUID-… (0x…)]`, then the queues, command
/// buffers and objects it names).
unsafe extern "system" fn logged(
    severity: vk::DebugUtilsMessageSeverityFlagsEXT,
    kind: vk::DebugUtilsMessageTypeFlagsEXT,
    data: *const vk::DebugUtilsMessengerCallbackDataEXT<'_>,
    user: *mut c_void,
) -> vk::Bool32 {
    if std::thread::panicking() || data.is_null() || user.is_null() {
        return vk::FALSE;
    }
    // SAFETY: the layer passes valid callback data for the call, and
    // `user` is the messenger's `Muted`, alive until it is destroyed
    let (data, mutes) = unsafe { (&*data, &*user.cast::<Muted>()) };
    if muted(data.message_id_number, mutes) {
        return vk::FALSE;
    }
    let level = level(severity);
    // SAFETY (all below): the strings and arrays are the layer's, valid
    // for the call, with the counts it gives
    let id = text(unsafe { data.message_id_name_as_c_str() });
    let message = text(unsafe { data.message_as_c_str() });
    let _ = std::panic::catch_unwind(|| {
        log::log!(level, "{kind:?} [{id} (0x{:x})]\n\t{message}", data.message_id_number);
    });
    let labels = |p: *const vk::DebugUtilsLabelEXT<'_>, n: u32| -> String {
        if n == 0 || p.is_null() {
            return String::new();
        }
        let labels = unsafe { std::slice::from_raw_parts(p, n as usize) };
        // (a label without a name is left out, as wgpu-hal does)
        let names: Vec<_> = labels
            .iter()
            .filter_map(|l| unsafe { l.label_name_as_c_str() }.map(|s| s.to_string_lossy().into_owned()))
            .collect();
        names.join(", ")
    };
    let queues = labels(data.p_queue_labels, data.queue_label_count);
    let buffers = labels(data.p_cmd_buf_labels, data.cmd_buf_label_count);
    let objects = if data.object_count == 0 || data.p_objects.is_null() {
        String::new()
    } else {
        let objects = unsafe { std::slice::from_raw_parts(data.p_objects, data.object_count as usize) };
        let names: Vec<_> = objects
            .iter()
            .map(|o| {
                let name = unsafe { o.object_name_as_c_str() }.map_or_else(|| String::from("?"), |s| s.to_string_lossy().into_owned());
                format!("(type: {:?}, hndl: 0x{:x}, name: {name})", o.object_type, o.object_handle)
            })
            .collect();
        names.join(", ")
    };
    let _ = std::panic::catch_unwind(|| {
        if !queues.is_empty() {
            log::log!(level, "\tqueues: {queues}");
        }
        if !buffers.is_empty() {
            log::log!(level, "\tcommand buffers: {buffers}");
        }
        if !objects.is_empty() {
            log::log!(level, "\tobjects: {objects}");
        }
    });
    vk::FALSE
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Synchronization checks whenever the layer offers its features, the
    /// GPU-assisted ones only for `gpu`, nothing when it offers none.
    #[test]
    fn features_follow_wgpu_hal() {
        use vk::ValidationFeatureEnableEXT as F;
        assert_eq!(features(true, false), [F::SYNCHRONIZATION_VALIDATION]);
        assert_eq!(
            features(true, true),
            [F::SYNCHRONIZATION_VALIDATION, F::GPU_ASSISTED, F::GPU_ASSISTED_RESERVE_BINDING_SLOT]
        );
        assert!(features(false, true).is_empty());
    }

    /// The features are chained with their extension enabled, or neither is.
    #[test]
    fn features_come_with_their_extension() {
        for (offered, gpu) in [(true, false), (true, true), (false, false), (false, true)] {
            let validation = Validation {
                features: features(offered, gpu),
                muted: Box::new(Muted {
                    label_range: false,
                    obs: false,
                }),
            };
            assert_eq!(validation.features().is_some(), offered);
            assert_eq!(validation.extension(), offered.then_some(c"VK_EXT_validation_features"));
        }
    }

    /// Errors always; warnings, information and verbose messages as far as
    /// the log shows them.
    #[test]
    fn severities_follow_the_log() {
        use vk::DebugUtilsMessageSeverityFlagsEXT as S;
        assert_eq!(severity(log::LevelFilter::Error), S::ERROR);
        assert_eq!(severity(log::LevelFilter::Warn), S::ERROR | S::WARNING);
        assert_eq!(severity(log::LevelFilter::Info), S::ERROR | S::WARNING | S::INFO);
        assert_eq!(severity(log::LevelFilter::Trace), S::ERROR | S::WARNING | S::INFO | S::VERBOSE);
    }

    /// The messages wgpu-hal mutes are muted here too, the layer- and
    /// OBS-bound ones only where that applies; others are logged.
    #[test]
    fn mutes_follow_wgpu_hal() {
        let none = Muted {
            label_range: false,
            obs: false,
        };
        let both = Muted {
            label_range: true,
            obs: true,
        };
        for always in [0x4c8929c1, 0x45ef177c, 0xb210f7c2_u32 as i32] {
            assert!(muted(always, &none));
        }
        for bound in [0x56146426, 0x45125641] {
            assert!(!muted(bound, &none));
            assert!(muted(bound, &both));
        }
        assert!(!muted(0x1234, &both));
        assert_eq!(level(vk::DebugUtilsMessageSeverityFlagsEXT::INFO), log::Level::Debug);
        assert_eq!(level(vk::DebugUtilsMessageSeverityFlagsEXT::ERROR), log::Level::Error);
    }
}
