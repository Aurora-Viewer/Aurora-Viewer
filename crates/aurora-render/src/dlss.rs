// Third-party notices of this file, both MIT License (NOTICE.md):
// - the `sl` module restates names, values and structure layouts of NVIDIA
//   Streamline's public headers (https://github.com/NVIDIA-RTX/Streamline):
//   Copyright (c) 2022-2024 NVIDIA CORPORATION. All rights reserved
// - the wgpu side follows the dlss_wgpu crate
//   (https://github.com/bevyengine/dlss_wgpu, MIT OR Apache-2.0, used here
//   under MIT): Copyright (c) the dlss_wgpu contributors.
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.

//! NVIDIA DLSS super resolution in FSR's place, from files the user adds,
//! in a build with the `dlss` feature (off by default).
//!
//! The viewer speaks only NVIDIA Streamline's public interface (`sl`:
//! the names, values and layouts of Streamline's MIT-licensed headers),
//! loaded at run time from a folder of the user's (`AURORA_DLSS_DIR`, else
//! `$XDG_DATA_HOME/aurora-dlss` on Linux, `%LOCALAPPDATA%\aurora-dlss` on
//! Windows). Nothing of NVIDIA's is linked into the viewer or shipped with
//! it:
//!
//! - Windows (x86-64): NVIDIA's signed Streamline release, its `bin/x64`
//!   files (`sl.interposer.dll`, `sl.common.dll`, `sl.dlss.dll`,
//!   `nvngx_dlss.dll`), which the user downloads from NVIDIA. The Vulkan
//!   instance is made through `sl.interposer.dll`, so that Streamline sees
//!   the instance and device made.
//! - Linux: `libsl_ngx.so`, sl-ngx (MIT), which implements that interface
//!   for Vulkan on NVIDIA NGX, built by the user against their own copy of
//!   the DLSS SDK, beside the SDK's `libnvidia-ngx-dlss.so.*`. NVIDIA ships
//!   Streamline for Windows only; the viewer names the instance and device
//!   to it (`slSetVulkanInfo`, manual hooking).
//!
//! `scripts/dlss-setup.sh` and `scripts/dlss-setup.ps1` set the folder up:
//! docs/DLSS.md. Without the folder or its files the viewer says so in the
//! log and FSR draws.
//!
//! When the files are there the instance and the device are opened with
//! the DLSS extensions, and DLSS draws while the anti-aliasing is FSR and
//! Preferences › Graphics › FSR › DLSS is on (`RenderSettings::dlss`;
//! `AURORA_DLSS=1` or `0` overrides it for a test). FSR's render size,
//! jitter and texture bias stay as they are; DLSS takes the same inputs
//! (the HDR scene, its depth, the prepass motion) and writes the image the
//! post passes read instead of FSR's. Without the feature [`Dlss::new`]
//! gives nothing and the renderer runs as before.
//!
//! The wgpu side follows the `dlss_wgpu` crate (MIT OR Apache-2.0,
//! Copyright (c) the dlss_wgpu contributors).

/// What DLSS reads, all at the render size (the same views as FSR's).
#[cfg_attr(
    not(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64")))),
    allow(dead_code)
)]
pub(crate) struct Inputs<'a> {
    pub color: &'a wgpu::TextureView,
    pub depth: &'a wgpu::TextureView,
    pub motion: &'a wgpu::TextureView,
    /// the automatic exposure's state, the whole exposure the tone mapping
    /// applies at `exposure::STATE_WHOLE_OFFSET` ([`DlssExposure::Viewer`])
    pub exposure: &'a wgpu::Buffer,
    /// the scene pass's G-buffer and base colour, for Ray Reconstruction's
    /// guides (`RenderSettings::rr_guides`); None without them
    pub gbuf: Option<&'a wgpu::TextureView>,
    pub albedo: Option<&'a wgpu::TextureView>,
    /// a second depth and motion for frame generation, where the two above
    /// are not all it reads: with Ray Reconstruction, whose own copies
    /// leave the faint blended faces out (renderer.rs `RrInputs`), the
    /// occlusion's depth and the motion beside it, every blended face
    /// drawn over both. It reads the nearer of the two surfaces (`FgIn`)
    pub fg: Option<(&'a wgpu::TextureView, &'a wgpu::TextureView)>,
}

/// The frame's values (fsr.rs `FrameInputs`).
#[cfg_attr(
    not(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64")))),
    allow(dead_code)
)]
pub(crate) struct Frame {
    pub motion_reproj: [[f32; 4]; 4],
    /// where the jitter moved the image, in render pixels (y down)
    pub jitter: glam::Vec2,
    pub reset: bool,
    pub motion_on: bool,
    /// the camera's projection, without the jitter
    pub proj: glam::Mat4,
    /// world to camera
    pub view: glam::Mat4,
    pub camera_pos: glam::Vec3,
    pub near: f32,
    pub far: f32,
    /// vertical field of view, radians
    pub fov_y: f32,
    /// the steps of the G-buffer's fourth channel (renderer.rs `gbuf_steps`)
    pub gbuf_steps: [u32; 2],
}

/// Streamline's render sizes already asked, of one start of Streamline: a new start (a
/// new device) asks again, and a size Streamline did not give is asked again
/// next time rather than kept.
#[cfg_attr(
    not(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64")))),
    allow(dead_code)
)]
struct Answers<K> {
    /// the start of Streamline that gave `sizes` (0: none yet)
    start: u64,
    sizes: Vec<(K, (u32, u32))>,
}

#[cfg_attr(
    not(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64")))),
    allow(dead_code)
)]
impl<K: PartialEq> Answers<K> {
    const fn new() -> Self {
        Self {
            start: 0,
            sizes: Vec::new(),
        }
    }

    /// The size kept for `key`, when Streamline is still the start that gave it.
    fn get(&self, start: Option<u64>, key: &K) -> Option<(u32, u32)> {
        if start != Some(self.start) {
            return None;
        }
        self.sizes.iter().find(|(k, _)| k == key).map(|(_, size)| *size)
    }

    /// What `start` answered for `key`; a start other than the kept one's
    /// forgets the others first.
    fn put(&mut self, start: u64, key: K, size: Option<(u32, u32)>) {
        if start != self.start {
            self.start = start;
            self.sizes.clear();
        }
        if let Some(size) = size {
            self.sizes.push((key, size));
        }
    }
}

/// Streamline refused to start on the device counted `opens`, when `refused_at` is
/// the count kept at the refusal (0: none). Kept until another device opens
/// or the user tries again (`imp::REFUSED`).
#[cfg_attr(
    not(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64")))),
    allow(dead_code)
)]
fn refused(refused_at: u64, opens: u64) -> bool {
    refused_at != 0 && refused_at == opens
}

/// `lock`, taken within `wait` or not at all. For Streamline's lock where a
/// device loss may have left a thread inside a Streamline call that never
/// returns, holding it (`imp::let_go`): the device opened after the loss
/// must not wait for it for ever. A lock poisoned by a panic is taken (the
/// state behind it is plain values).
#[cfg_attr(
    not(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64")))),
    allow(dead_code)
)]
fn lock_within<T>(lock: &std::sync::Mutex<T>, wait: std::time::Duration) -> Option<std::sync::MutexGuard<'_, T>> {
    let deadline = std::time::Instant::now() + wait;
    loop {
        match lock.try_lock() {
            Ok(held) => return Some(held),
            Err(std::sync::TryLockError::Poisoned(e)) => return Some(e.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            Err(std::sync::TryLockError::WouldBlock) => return None,
        }
    }
}

/// Streamline's interface (`sl.h`, `sl_dlss.h`, `sl_helpers_vk.h`, MIT,
/// Copyright (c) NVIDIA Corporation: NOTICE.md), opened at run time from
/// the user's folder: the functions the viewer calls and the structures
/// they take.
#[cfg(all(feature = "dlss", windows, target_arch = "x86_64"))]
#[path = "dlss_nr.rs"]
mod dlss_nr;

#[cfg(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64"))))]
mod sl {
    use ash::vk;
    use std::ffi::{CStr, c_char, c_void};

    /// `sl::kSDKVersion` of the headers these layouts are from (2.14.16).
    pub const SDK_VERSION: u64 = (2 << 48) | (14 << 32) | (16 << 16) | 0xfedc;

    /// `sl::Feature`
    pub const FEATURE_DLSS: u32 = 0;
    pub const FEATURE_DLSS_RR: u32 = 1001;
    /// `kFeatureDLSS_G`: frame generation (`RenderSettings::dlss_fg`).
    /// sl-ngx has the caller evaluate it; Windows' Streamline makes the
    /// frames itself, at the window's present.
    pub const FEATURE_DLSS_G: u32 = 1000;
    /// `kFeatureReflex` and `kFeaturePCL`: frame generation in Windows'
    /// Streamline runs only with both (its markers name the frame each
    /// present shows).
    #[cfg_attr(not(windows), allow(dead_code))]
    pub const FEATURE_REFLEX: u32 = 3;
    #[cfg_attr(not(windows), allow(dead_code))]
    pub const FEATURE_PCL: u32 = 4;

    /// `sl::Result`: `eOk` and the values the viewer tells apart.
    pub const OK: i32 = 0;
    pub const ERROR_DRIVER_OUT_OF_DATE: i32 = 2;
    #[cfg_attr(not(windows), allow(dead_code, reason = "Windows' Reflex only"))]
    pub const ERROR_REFLEX_API: i32 = 14;
    pub const ERROR_INVALID_PARAMETER: i32 = 25;

    /// `sl::Result`'s name, for the log.
    pub fn result_name(r: i32) -> &'static str {
        const NAMES: [&str; 40] = [
            "eOk",
            "eErrorIO",
            "eErrorDriverOutOfDate",
            "eErrorOSOutOfDate",
            "eErrorOSDisabledHWS",
            "eErrorDeviceNotCreated",
            "eErrorNoSupportedAdapterFound",
            "eErrorAdapterNotSupported",
            "eErrorNoPlugins",
            "eErrorVulkanAPI",
            "eErrorDXGIAPI",
            "eErrorD3DAPI",
            "eErrorNRDAPI",
            "eErrorNVAPI",
            "eErrorReflexAPI",
            "eErrorNGXFailed",
            "eErrorJSONParsing",
            "eErrorMissingProxy",
            "eErrorMissingResourceState",
            "eErrorInvalidIntegration",
            "eErrorMissingInputParameter",
            "eErrorNotInitialized",
            "eErrorComputeFailed",
            "eErrorInitNotCalled",
            "eErrorExceptionHandler",
            "eErrorInvalidParameter",
            "eErrorMissingConstants",
            "eErrorDuplicatedConstants",
            "eErrorMissingOrInvalidAPI",
            "eErrorCommonConstantsMissing",
            "eErrorUnsupportedInterface",
            "eErrorFeatureMissing",
            "eErrorFeatureNotSupported",
            "eErrorFeatureMissingHooks",
            "eErrorFeatureFailedToLoad",
            "eErrorFeatureWrongPriority",
            "eErrorFeatureMissingDependency",
            "eErrorFeatureManagerInvalidState",
            "eErrorInvalidState",
            "eWarnOutOfVRAM",
        ];
        usize::try_from(r)
            .ok()
            .and_then(|i| NAMES.get(i))
            .copied()
            .unwrap_or("an unknown result")
    }

    /// `sl::Result` as an error the log can show.
    pub fn check(r: i32) -> Result<(), String> {
        if r == OK {
            Ok(())
        } else {
            Err(format!("{} ({r})", result_name(r)))
        }
    }

    /// `sl::DLSSMode`
    pub mod mode {
        pub const MAX_PERFORMANCE: u32 = 1;
        pub const BALANCED: u32 = 2;
        pub const MAX_QUALITY: u32 = 3;
        pub const ULTRA_PERFORMANCE: u32 = 4;
        pub const DLAA: u32 = 6;
    }

    /// `sl::BufferType`
    pub mod buffer {
        pub const DEPTH: u32 = 0;
        pub const MOTION_VECTORS: u32 = 1;
        pub const HUDLESS_COLOR: u32 = 2;
        pub const SCALING_INPUT_COLOR: u32 = 3;
        pub const SCALING_OUTPUT_COLOR: u32 = 4;
        pub const ALBEDO: u32 = 7;
        pub const SPECULAR_ALBEDO: u32 = 8;
        /// a 1 x 1 texture, the exposure the tone mapping applies to the
        /// colour (DLSS guide, §4.0)
        pub const EXPOSURE: u32 = 13;
        /// normals with the roughness in w (`DLSSDNormalRoughnessMode::ePacked`)
        pub const NORMAL_ROUGHNESS: u32 = 14;
        /// `kBufferTypeUIColorAndAlpha`: the interface alone, premultiplied,
        /// alpha 0 where there is none (DLSS-G guide, UI handling)
        #[cfg_attr(not(windows), allow(dead_code))]
        pub const UI_COLOR_AND_ALPHA: u32 = 23;
    }

    /// `sl::DLSSDNormalRoughnessMode::ePacked`
    pub const ROUGHNESS_PACKED: u32 = 1;

    /// `sl::ResourceLifecycle::eValidUntilEvaluate`: the viewer's images
    /// stay as they are until `slEvaluateFeature` returns.
    pub const VALID_UNTIL_EVALUATE: u32 = 2;
    /// `sl::ResourceLifecycle::eValidUntilPresent`: the image stays as
    /// tagged until the frame is presented, and the library makes no copy
    /// of it (`ResourceTag::until_present`).
    #[cfg_attr(not(windows), allow(dead_code))]
    pub const VALID_UNTIL_PRESENT: u32 = 1;
    /// `sl::ResourceType::eTex2d`
    pub const TEX_2D: u8 = 0;
    /// `sl::RenderAPI::eVulkan`
    pub const VULKAN: u32 = 2;
    /// `sl::EngineType::eCustom`
    pub const ENGINE_CUSTOM: u32 = 0;
    /// `sl::LogLevel::eDefault`
    pub const LOG_DEFAULT: u32 = 1;
    /// `sl::LogType`
    pub const LOG_WARN: u32 = 1;
    pub const LOG_ERROR: u32 = 2;
    /// `sl::PreferenceFlags`
    pub const DISABLE_CL_STATE_TRACKING: u64 = 1;
    pub const DISABLE_DEBUG_TEXT: u64 = 1 << 1;
    #[cfg_attr(windows, allow(dead_code))]
    pub const USE_MANUAL_HOOKING: u64 = 1 << 2;
    /// needed for `slSetTagForFrame` (NVIDIA's Streamline refuses it without)
    pub const USE_FRAME_BASED_RESOURCE_TAGGING: u64 = 1 << 7;

    /// `sl::Boolean`
    pub const FALSE: u8 = 0;
    pub const TRUE: u8 = 1;
    pub fn boolean(b: bool) -> u8 {
        if b { TRUE } else { FALSE }
    }

    /// A struct's type id: its GUID's 16 bytes as a C++ compiler lays
    /// them out on x86-64 (tests/layout.expected in sl-ngx).
    pub type Guid = [u8; 16];

    /// `sl::BaseStructure`: every struct the interface passes starts with
    /// it.
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct Base {
        pub next: *mut Base,
        pub id: Guid,
        pub version: usize,
    }

    impl Base {
        pub const fn of(id: Guid, version: usize) -> Self {
            Self {
                next: std::ptr::null_mut(),
                id,
                version,
            }
        }
    }

    macro_rules! id {
        ($(#[$m:meta])* $name:ident, $version:expr, [$($b:literal)*]) => {
            $(#[$m])*
            pub const $name: (Guid, usize) = ([$($b),*], $version);
        };
    }
    id!(PREFERENCES, 1, [0x65 0x09 0xa1 0x1c 0x8e 0xbf 0x2b 0x43 0x8d 0xa1 0x67 0x16 0xd8 0x79 0xfb 0x14]);
    id!(#[cfg_attr(windows, allow(dead_code))] VULKAN_INFO, 3, [0xd5 0x6f 0xed 0x0e 0xcd 0x82 0xa9 0x43 0xbd 0xb5 0x47 0xa5 0xba 0x2f 0x45 0xd6]);
    id!(FEATURE_REQUIREMENTS, 2, [0x97 0x40 0x71 0x66 0x6d 0xac 0xc6 0x4b 0x89 0x15 0x1e 0x0f 0x55 0xa6 0xb6 0x1f]);
    id!(RESOURCE, 1, [0xcf 0x70 0x9d 0x3a 0x18 0x24 0x72 0x4b 0x83 0x91 0x13 0xf8 0x72 0x1c 0x72 0x61]);
    id!(RESOURCE_TAG, 1, [0xad 0x5a 0x6a 0x4c 0x45 0xb4 0x6c 0x49 0x87 0xff 0x1a 0xf3 0x84 0x5b 0xe6 0x53]);
    id!(CONSTANTS, 2, [0xd7 0x5a 0xd3 0xdc 0x4a 0x4e 0xad 0x4b 0xa9 0x0c 0xe0 0xc4 0x9e 0xb2 0x3a 0xfe]);
    id!(DLSS_OPTIONS, 3, [0xe4 0x26 0xc8 0x6a 0x61 0x4c 0x01 0x41 0xa9 0x2d 0x63 0x8d 0x42 0x10 0x57 0xb8]);
    id!(DLSS_OPTIMAL_SETTINGS, 1, [0x57 0x09 0x1d 0xef 0x58 0xfd 0xf7 0x4d 0xb5 0x04 0x8b 0x69 0xd8 0xaa 0x6b 0x76]);
    id!(DLSSD_OPTIONS, 3, [0x04 0x75 0xd8 0x0a 0x4e 0x77 0xf3 0x4b 0x96 0x33 0xa4 0x4d 0x1f 0x7f 0x9c 0xb8]);
    id!(DLSSD_OPTIMAL_SETTINGS, 1, [0x37 0xc6 0xd0 0xfb 0x8f 0xa2 0xf2 0x41 0xbc 0x91 0xb4 0x21 0xfa 0xee 0x8e 0x1e]);
    id!(VIEWPORT_HANDLE, 1, [0x35 0x64 0x1b 0x17 0x3c 0x9b 0xc8 0x4f 0x99 0x94 0xfb 0xe5 0x25 0x69 0xaa 0xa4]);
    id!(ADAPTER_INFO, 1, [0x5f 0x31 0x77 0x06 0x46 0xa7 0x92 0x44 0x9f 0x42 0xcb 0x61 0x42 0xc9 0xc3 0xd4]);
    id!(#[cfg_attr(not(windows), allow(dead_code))] DLSSG_OPTIONS, 5, [0xcb 0xf1 0xc5 0xfa 0xfd 0x2d 0x36 0x4f 0xa1 0xe6 0x3a 0x9e 0x86 0x52 0x56 0xc5]);
    id!(#[cfg_attr(not(windows), allow(dead_code))] DLSSG_STATE, 4, [0xe1 0xc8 0x8a 0xcc 0x79 0xa1 0xf5 0x44 0x97 0xfa 0xe7 0x41 0x12 0xf9 0xbc 0x61]);
    id!(#[cfg_attr(not(windows), allow(dead_code))] REFLEX_OPTIONS, 1, [0x1a 0xf8 0x3a 0xf0 0x0b 0x6d 0x02 0x49 0xa6 0x51 0xc4 0x96 0x5e 0x21 0x54 0x34]);

    const fn base((id, version): (Guid, usize)) -> Base {
        Base::of(id, version)
    }

    /// `sl::DLSSGMode`
    #[cfg_attr(not(windows), allow(dead_code))]
    pub mod dlssg_mode {
        pub const OFF: u32 = 0;
        pub const ON: u32 = 1;
    }

    /// `sl::DLSSGFlags::eRetainResourcesWhenOff`: a pause (a frame DLSS
    /// did not draw, a modal's blur) keeps the feature's memory.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub const DLSSG_RETAIN_RESOURCES_WHEN_OFF: u32 = 1 << 3;

    /// `sl::DLSSGOptions` (sl_dlss_g.h, version 5)
    #[repr(C)]
    #[cfg_attr(not(windows), allow(dead_code))]
    pub struct DlssgOptions {
        pub base: Base,
        pub mode: u32,
        pub num_frames_to_generate: u32,
        pub flags: u32,
        pub dynamic_res_width: u32,
        pub dynamic_res_height: u32,
        pub num_back_buffers: u32,
        pub mvec_depth_width: u32,
        pub mvec_depth_height: u32,
        pub color_width: u32,
        pub color_height: u32,
        pub color_buffer_format: u32,
        pub mvec_buffer_format: u32,
        pub depth_buffer_format: u32,
        pub hud_less_buffer_format: u32,
        pub ui_buffer_format: u32,
        pub on_error_callback: *const c_void,
        pub reserved_15: u8,
        pub queue_parallelism_mode: u32,
        pub enable_user_interface_recomposition: u8,
        pub dynamic_target_frame_rate: f32,
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    impl DlssgOptions {
        /// The header's defaults, with `mode` and `frames` generated per
        /// frame drawn (1 for 2x).
        pub fn new(mode: u32, frames: u32, flags: u32) -> Self {
            Self {
                base: base(DLSSG_OPTIONS),
                mode,
                num_frames_to_generate: frames,
                flags,
                dynamic_res_width: 0,
                dynamic_res_height: 0,
                num_back_buffers: 0,
                mvec_depth_width: 0,
                mvec_depth_height: 0,
                color_width: 0,
                color_height: 0,
                color_buffer_format: 0,
                mvec_buffer_format: 0,
                depth_buffer_format: 0,
                hud_less_buffer_format: 0,
                ui_buffer_format: 0,
                on_error_callback: std::ptr::null(),
                // `Boolean::eInvalid`, as the header leaves it
                reserved_15: 2,
                queue_parallelism_mode: 0,
                enable_user_interface_recomposition: FALSE,
                dynamic_target_frame_rate: 0.0,
            }
        }
    }

    /// `sl::DLSSGStatus` bits, for the log.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn dlssg_status(status: u32) -> String {
        if status == 0 {
            return String::from("ok");
        }
        let names = [
            (1, "resolution too low"),
            (2, "Reflex not detected"),
            (4, "HDR format not supported"),
            (8, "common constants invalid"),
            (16, "back buffer index not asked"),
        ];
        let mut out: Vec<String> = names
            .iter()
            .filter(|(bit, _)| status & bit != 0)
            .map(|(_, name)| String::from(*name))
            .collect();
        let rest = status & !31;
        if rest != 0 {
            out.push(format!("0x{rest:x}"));
        }
        out.join(", ")
    }

    /// `sl::DLSSGState` (sl_dlss_g.h, version 4)
    #[repr(C)]
    #[cfg_attr(not(windows), allow(dead_code))]
    pub struct DlssgState {
        pub base: Base,
        pub estimated_vram_usage_in_bytes: u64,
        pub status: u32,
        pub min_width_or_height: u32,
        pub num_frames_actually_presented: u32,
        pub num_frames_to_generate_max: u32,
        pub reserved_4: u8,
        pub is_vsync_support_available: u8,
        pub inputs_processing_completion_fence: *mut c_void,
        pub last_present_inputs_processing_completion_fence_value: u64,
        pub is_dynamic_mfg_supported: u8,
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    impl DlssgState {
        pub fn new() -> Self {
            Self {
                base: base(DLSSG_STATE),
                estimated_vram_usage_in_bytes: 0,
                status: 0,
                min_width_or_height: 0,
                num_frames_actually_presented: 0,
                num_frames_to_generate_max: 0,
                reserved_4: 2,
                is_vsync_support_available: FALSE,
                inputs_processing_completion_fence: std::ptr::null_mut(),
                last_present_inputs_processing_completion_fence_value: 0,
                is_dynamic_mfg_supported: FALSE,
            }
        }
    }

    /// `sl::ReflexOptions` (sl_reflex.h, version 1)
    #[repr(C)]
    pub struct ReflexOptions {
        pub base: Base,
        pub mode: u32,
        pub frame_limit_us: u32,
        pub use_markers_to_optimize: bool,
        pub virtual_key: u16,
        pub id_thread: u32,
    }

    impl ReflexOptions {
        /// `mode` an `sl::ReflexMode` ([`crate::DlssReflex::sl_mode`]),
        /// without a frame limit
        pub fn new(mode: u32) -> Self {
            Self {
                base: base(REFLEX_OPTIONS),
                mode,
                frame_limit_us: 0,
                use_markers_to_optimize: false,
                virtual_key: 0,
                id_thread: 0,
            }
        }
    }

    /// `sl::PCLMarker`: the frame's stages, each told with its token.
    pub mod pcl {
        pub const SIMULATION_START: u32 = 0;
        pub const SIMULATION_END: u32 = 1;
        pub const RENDER_SUBMIT_START: u32 = 2;
        pub const RENDER_SUBMIT_END: u32 = 3;
        pub const PRESENT_START: u32 = 4;
        pub const PRESENT_END: u32 = 5;
    }

    /// `sl::Preferences`
    #[repr(C)]
    pub struct Preferences {
        pub base: Base,
        pub show_console: bool,
        pub log_level: u32,
        pub paths_to_plugins: *const *const Wide,
        pub num_paths_to_plugins: u32,
        pub path_to_logs_and_data: *const Wide,
        pub allocate_callback: *const c_void,
        pub release_callback: *const c_void,
        pub log_message_callback: Option<unsafe extern "C" fn(u32, *const c_char)>,
        pub flags: u64,
        pub features_to_load: *const u32,
        pub num_features_to_load: u32,
        pub application_id: u32,
        pub engine: u32,
        pub engine_version: *const c_char,
        pub project_id: *const c_char,
        pub render_api: u32,
    }

    impl Preferences {
        pub fn new() -> Self {
            Self {
                base: base(PREFERENCES),
                show_console: false,
                log_level: LOG_DEFAULT,
                paths_to_plugins: std::ptr::null(),
                num_paths_to_plugins: 0,
                path_to_logs_and_data: std::ptr::null(),
                allocate_callback: std::ptr::null(),
                release_callback: std::ptr::null(),
                log_message_callback: None,
                flags: 0,
                features_to_load: std::ptr::null(),
                num_features_to_load: 0,
                application_id: 0,
                engine: ENGINE_CUSTOM,
                engine_version: std::ptr::null(),
                project_id: std::ptr::null(),
                render_api: VULKAN,
            }
        }
    }

    /// `sl::VulkanInfo` (Linux: the viewer opens the device itself and
    /// tells the library which; Windows: the interposer sees them made).
    #[repr(C)]
    #[cfg_attr(windows, allow(dead_code))]
    pub struct VulkanInfo {
        pub base: Base,
        pub device: vk::Device,
        pub instance: vk::Instance,
        pub physical_device: vk::PhysicalDevice,
        pub compute_queue_index: u32,
        pub compute_queue_family: u32,
        pub graphics_queue_index: u32,
        pub graphics_queue_family: u32,
        pub optical_flow_queue_index: u32,
        pub optical_flow_queue_family: u32,
        pub use_native_optical_flow_mode: bool,
        pub compute_queue_create_flags: u32,
        pub graphics_queue_create_flags: u32,
        pub optical_flow_queue_create_flags: u32,
    }

    impl VulkanInfo {
        #[cfg_attr(windows, allow(dead_code))]
        pub fn new(instance: vk::Instance, physical_device: vk::PhysicalDevice, device: vk::Device) -> Self {
            Self {
                base: base(VULKAN_INFO),
                device,
                instance,
                physical_device,
                compute_queue_index: 0,
                compute_queue_family: 0,
                graphics_queue_index: 0,
                graphics_queue_family: 0,
                optical_flow_queue_index: 0,
                optical_flow_queue_family: 0,
                use_native_optical_flow_mode: false,
                compute_queue_create_flags: 0,
                graphics_queue_create_flags: 0,
                optical_flow_queue_create_flags: 0,
            }
        }
    }

    /// `sl::FeatureRequirements`: the strings it points to are the
    /// library's, kept until its next call.
    #[repr(C)]
    pub struct FeatureRequirements {
        pub base: Base,
        pub flags: u32,
        pub max_num_cpu_threads: u32,
        pub max_num_viewports: u32,
        pub num_required_tags: u32,
        pub required_tags: *const c_void,
        pub os_version_detected: [u32; 3],
        pub os_version_required: [u32; 3],
        pub driver_version_detected: [u32; 3],
        pub driver_version_required: [u32; 3],
        pub vk_num_compute_queues_required: u32,
        pub vk_num_graphics_queues_required: u32,
        pub vk_num_device_extensions: u32,
        pub vk_device_extensions: *const *const c_char,
        pub vk_num_instance_extensions: u32,
        pub vk_instance_extensions: *const *const c_char,
        pub vk_num_features12: u32,
        pub vk_features12: *const *const c_char,
        pub vk_num_features13: u32,
        pub vk_features13: *const *const c_char,
        pub vk_num_optical_flow_queues_required: u32,
    }

    impl FeatureRequirements {
        pub fn new() -> Self {
            // SAFETY: plain integers and pointers, for which all zeroes is
            // a value (null, 0)
            let mut r: Self = unsafe { std::mem::zeroed() };
            r.base = base(FEATURE_REQUIREMENTS);
            r
        }

        /// The names in `list` (`count` of them), copied.
        ///
        /// # Safety
        /// `list` is the library's, from the call that filled `self`, and
        /// no other call has been made since.
        pub unsafe fn names(list: *const *const c_char, count: u32) -> Vec<std::ffi::CString> {
            if list.is_null() {
                return Vec::new();
            }
            (0..count as usize)
                .filter_map(|i| {
                    // SAFETY: `count` entries, each a nul-ended string or
                    // null (the caller's contract)
                    let p = unsafe { *list.add(i) };
                    (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_owned())
                })
                .collect()
        }
    }

    /// `sl::Resource`, as a Vulkan image (its view, image, layout, size and
    /// format).
    #[repr(C)]
    pub struct Resource {
        pub base: Base,
        pub kind: u8,
        pub native: *mut c_void,
        pub memory: *mut c_void,
        pub view: *mut c_void,
        /// the image's `VkImageLayout` as tagged
        pub state: u32,
        pub width: u32,
        pub height: u32,
        /// `VkFormat`
        pub native_format: u32,
        pub mip_levels: u32,
        pub array_layers: u32,
        pub gpu_virtual_address: u64,
        /// `VkImageCreateFlags`
        pub flags: u32,
        /// `VkImageUsageFlags`
        pub usage: u32,
        pub internal_flags: u32,
    }

    impl Resource {
        #[allow(clippy::too_many_arguments)]
        pub fn image(
            image: vk::Image,
            view: vk::ImageView,
            layout: vk::ImageLayout,
            format: vk::Format,
            usage: vk::ImageUsageFlags,
            width: u32,
            height: u32,
        ) -> Self {
            use ash::vk::Handle;
            Self {
                base: base(RESOURCE),
                kind: TEX_2D,
                native: image.as_raw() as *mut c_void,
                memory: std::ptr::null_mut(),
                view: view.as_raw() as *mut c_void,
                state: layout.as_raw() as u32,
                width,
                height,
                native_format: format.as_raw() as u32,
                mip_levels: 1,
                array_layers: 1,
                gpu_virtual_address: 0,
                flags: 0,
                usage: usage.as_raw(),
                internal_flags: 0,
            }
        }
    }

    /// `sl::Extent`
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct Extent {
        pub top: u32,
        pub left: u32,
        pub width: u32,
        pub height: u32,
    }

    /// `sl::ResourceTag`
    #[repr(C)]
    pub struct ResourceTag {
        pub base: Base,
        pub resource: *mut Resource,
        pub kind: u32,
        pub lifecycle: u32,
        pub extent: Extent,
    }

    impl ResourceTag {
        pub fn new(resource: &mut Resource, kind: u32, extent: Extent) -> Self {
            Self {
                base: base(RESOURCE_TAG),
                resource,
                kind,
                lifecycle: VALID_UNTIL_EVALUATE,
                extent,
            }
        }

        /// Valid until the present ([`VALID_UNTIL_PRESENT`]): Windows'
        /// frame generation's inputs, the viewer's own copies. A tag valid
        /// until the evaluate, or only now, of an input frame generation
        /// has read at a present is copied by the library in the tag's
        /// command buffer (Streamline 2.14.16,
        /// `ResourceTaggingForFrame::setTag`), which needs the image to be
        /// a copy source.
        #[cfg_attr(not(windows), allow(dead_code))]
        pub fn until_present(mut self) -> Self {
            self.lifecycle = VALID_UNTIL_PRESENT;
            self
        }
    }

    /// `sl::float4x4`: four rows (row major, as the header says).
    pub type Float4x4 = [[f32; 4]; 4];

    /// `sl::Constants`
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct Constants {
        pub base: Base,
        pub camera_view_to_clip: Float4x4,
        pub clip_to_camera_view: Float4x4,
        pub clip_to_lens_clip: Float4x4,
        pub clip_to_prev_clip: Float4x4,
        pub prev_clip_to_clip: Float4x4,
        pub jitter_offset: [f32; 2],
        pub mvec_scale: [f32; 2],
        pub camera_pinhole_offset: [f32; 2],
        pub camera_pos: [f32; 3],
        pub camera_up: [f32; 3],
        pub camera_right: [f32; 3],
        pub camera_fwd: [f32; 3],
        pub camera_near: f32,
        pub camera_far: f32,
        pub camera_fov: f32,
        pub camera_aspect_ratio: f32,
        pub motion_vectors_invalid_value: f32,
        pub depth_inverted: u8,
        pub camera_motion_included: u8,
        pub motion_vectors_3d: u8,
        pub reset: u8,
        pub orthographic_projection: u8,
        pub motion_vectors_dilated: u8,
        pub motion_vectors_jittered: u8,
        pub min_relative_linear_depth_object_separation: f32,
    }

    // SAFETY: `base.next` is always null: nothing is chained to the
    // constants, so the struct is plain data
    unsafe impl Send for Constants {}
    // SAFETY: as above
    unsafe impl Sync for Constants {}

    /// `sl::INVALID_FLOAT`: a value the viewer has no answer for.
    pub const INVALID_FLOAT: f32 = f32::MAX;

    impl Constants {
        pub fn new() -> Self {
            Self {
                base: base(CONSTANTS),
                camera_view_to_clip: [[INVALID_FLOAT; 4]; 4],
                clip_to_camera_view: [[INVALID_FLOAT; 4]; 4],
                clip_to_lens_clip: [[INVALID_FLOAT; 4]; 4],
                clip_to_prev_clip: [[INVALID_FLOAT; 4]; 4],
                prev_clip_to_clip: [[INVALID_FLOAT; 4]; 4],
                jitter_offset: [INVALID_FLOAT; 2],
                mvec_scale: [INVALID_FLOAT; 2],
                camera_pinhole_offset: [INVALID_FLOAT; 2],
                camera_pos: [INVALID_FLOAT; 3],
                camera_up: [INVALID_FLOAT; 3],
                camera_right: [INVALID_FLOAT; 3],
                camera_fwd: [INVALID_FLOAT; 3],
                camera_near: INVALID_FLOAT,
                camera_far: INVALID_FLOAT,
                camera_fov: INVALID_FLOAT,
                camera_aspect_ratio: INVALID_FLOAT,
                motion_vectors_invalid_value: INVALID_FLOAT,
                depth_inverted: 2,
                camera_motion_included: 2,
                motion_vectors_3d: 2,
                reset: 2,
                orthographic_projection: FALSE,
                motion_vectors_dilated: FALSE,
                motion_vectors_jittered: FALSE,
                min_relative_linear_depth_object_separation: 40.0,
            }
        }
    }

    /// `sl::DLSSOptions`
    #[repr(C)]
    pub struct DlssOptions {
        pub base: Base,
        pub mode: u32,
        pub output_width: u32,
        pub output_height: u32,
        pub sharpness: f32,
        pub pre_exposure: f32,
        pub exposure_scale: f32,
        pub color_buffers_hdr: u8,
        pub indicator_invert_axis_x: u8,
        pub indicator_invert_axis_y: u8,
        pub dlaa_preset: u32,
        pub quality_preset: u32,
        pub balanced_preset: u32,
        pub performance_preset: u32,
        pub ultra_performance_preset: u32,
        pub ultra_quality_preset: u32,
        pub use_auto_exposure: u8,
        pub alpha_upscaling_enabled: u8,
    }

    impl DlssOptions {
        pub fn new(mode: u32, output: (u32, u32)) -> Self {
            Self {
                base: base(DLSS_OPTIONS),
                mode,
                output_width: output.0,
                output_height: output.1,
                sharpness: 0.0,
                pre_exposure: 1.0,
                exposure_scale: 1.0,
                color_buffers_hdr: TRUE,
                indicator_invert_axis_x: FALSE,
                indicator_invert_axis_y: FALSE,
                dlaa_preset: 0,
                quality_preset: 0,
                balanced_preset: 0,
                performance_preset: 0,
                ultra_performance_preset: 0,
                ultra_quality_preset: 0,
                use_auto_exposure: FALSE,
                alpha_upscaling_enabled: FALSE,
            }
        }

        /// The same model for every mode.
        pub fn preset(&mut self, preset: u32) {
            self.dlaa_preset = preset;
            self.quality_preset = preset;
            self.balanced_preset = preset;
            self.performance_preset = preset;
            self.ultra_performance_preset = preset;
            self.ultra_quality_preset = preset;
        }
    }

    /// `sl::DLSSOptimalSettings`
    #[repr(C)]
    pub struct DlssOptimalSettings {
        pub base: Base,
        pub optimal_render_width: u32,
        pub optimal_render_height: u32,
        pub optimal_sharpness: f32,
        pub render_width_min: u32,
        pub render_height_min: u32,
        pub render_width_max: u32,
        pub render_height_max: u32,
    }

    impl DlssOptimalSettings {
        pub fn new() -> Self {
            Self {
                base: base(DLSS_OPTIMAL_SETTINGS),
                optimal_render_width: 0,
                optimal_render_height: 0,
                optimal_sharpness: 0.0,
                render_width_min: 0,
                render_height_min: 0,
                render_width_max: 0,
                render_height_max: 0,
            }
        }
    }

    /// `sl::DLSSDOptions` (Ray Reconstruction's)
    #[repr(C)]
    pub struct DlssdOptions {
        pub base: Base,
        pub mode: u32,
        pub output_width: u32,
        pub output_height: u32,
        pub sharpness: f32,
        pub pre_exposure: f32,
        pub exposure_scale: f32,
        pub color_buffers_hdr: u8,
        pub indicator_invert_axis_x: u8,
        pub indicator_invert_axis_y: u8,
        pub normal_roughness_mode: u32,
        pub world_to_camera_view: Float4x4,
        pub camera_view_to_world: Float4x4,
        pub alpha_upscaling_enabled: u8,
        pub dlaa_preset: u32,
        pub quality_preset: u32,
        pub balanced_preset: u32,
        pub performance_preset: u32,
        pub ultra_performance_preset: u32,
        pub ultra_quality_preset: u32,
    }

    impl DlssdOptions {
        /// Roughness in the normals' w; the matrices are the identity
        /// until the frame's are set.
        pub fn new(mode: u32, output: (u32, u32)) -> Self {
            const IDENTITY: Float4x4 = [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ];
            Self {
                base: base(DLSSD_OPTIONS),
                mode,
                output_width: output.0,
                output_height: output.1,
                sharpness: 0.0,
                pre_exposure: 1.0,
                exposure_scale: 1.0,
                color_buffers_hdr: TRUE,
                indicator_invert_axis_x: FALSE,
                indicator_invert_axis_y: FALSE,
                normal_roughness_mode: ROUGHNESS_PACKED,
                world_to_camera_view: IDENTITY,
                camera_view_to_world: IDENTITY,
                alpha_upscaling_enabled: FALSE,
                dlaa_preset: 0,
                quality_preset: 0,
                balanced_preset: 0,
                performance_preset: 0,
                ultra_performance_preset: 0,
                ultra_quality_preset: 0,
            }
        }

        /// The same model for every mode.
        pub fn preset(&mut self, preset: u32) {
            self.dlaa_preset = preset;
            self.quality_preset = preset;
            self.balanced_preset = preset;
            self.performance_preset = preset;
            self.ultra_performance_preset = preset;
            self.ultra_quality_preset = preset;
        }
    }

    /// `sl::DLSSDOptimalSettings`: `sl::DLSSOptimalSettings`' fields under
    /// its own id.
    pub fn dlssd_optimal_settings() -> DlssOptimalSettings {
        let mut s = DlssOptimalSettings::new();
        s.base = base(DLSSD_OPTIMAL_SETTINGS);
        s
    }

    /// `sl::ViewportHandle`
    #[repr(C)]
    pub struct ViewportHandle {
        pub base: Base,
        pub value: u32,
    }

    impl ViewportHandle {
        pub fn new(value: u32) -> Self {
            Self {
                base: base(VIEWPORT_HANDLE),
                value,
            }
        }
    }

    /// `sl::AdapterInfo`, naming the adapter by its Vulkan handle.
    #[repr(C)]
    pub struct AdapterInfo {
        pub base: Base,
        pub device_luid: *const u8,
        pub device_luid_size_in_bytes: u32,
        pub vk_physical_device: vk::PhysicalDevice,
    }

    impl AdapterInfo {
        pub fn new(physical_device: vk::PhysicalDevice) -> Self {
            Self {
                base: base(ADAPTER_INFO),
                device_luid: std::ptr::null(),
                device_luid_size_in_bytes: 0,
                vk_physical_device: physical_device,
            }
        }
    }

    /// `sl::FrameToken`: the library's own object, known by its address.
    pub type FrameToken = *mut c_void;

    // sizes and offsets a C++ compiler gives Streamline's headers on x86-64
    // Linux (sl-ngx's tests/layout.expected); the Windows ABI lays these
    // structs out the same (no `long`, no `wchar_t` by value)
    const _: () = {
        use std::mem::{align_of, offset_of, size_of};
        assert!(size_of::<Base>() == 32 && offset_of!(Base, id) == 8 && offset_of!(Base, version) == 24);
        assert!(size_of::<Resource>() == 112);
        assert!(offset_of!(Resource, kind) == 32 && offset_of!(Resource, native) == 40);
        assert!(offset_of!(Resource, memory) == 48 && offset_of!(Resource, view) == 56);
        assert!(offset_of!(Resource, state) == 64 && offset_of!(Resource, width) == 68);
        assert!(offset_of!(Resource, height) == 72 && offset_of!(Resource, native_format) == 76);
        assert!(offset_of!(Resource, mip_levels) == 80 && offset_of!(Resource, array_layers) == 84);
        assert!(offset_of!(Resource, gpu_virtual_address) == 88 && offset_of!(Resource, flags) == 96);
        assert!(offset_of!(Resource, usage) == 100 && offset_of!(Resource, internal_flags) == 104);
        assert!(size_of::<ResourceTag>() == 64 && offset_of!(ResourceTag, resource) == 32);
        assert!(offset_of!(ResourceTag, kind) == 40 && offset_of!(ResourceTag, lifecycle) == 44);
        assert!(offset_of!(ResourceTag, extent) == 48);
        assert!(size_of::<Extent>() == 16 && align_of::<Extent>() == 4);
        assert!(size_of::<Constants>() == 456);
        assert!(offset_of!(Constants, camera_view_to_clip) == 32 && offset_of!(Constants, clip_to_camera_view) == 96);
        assert!(offset_of!(Constants, clip_to_lens_clip) == 160 && offset_of!(Constants, clip_to_prev_clip) == 224);
        assert!(offset_of!(Constants, prev_clip_to_clip) == 288 && offset_of!(Constants, jitter_offset) == 352);
        assert!(offset_of!(Constants, mvec_scale) == 360 && offset_of!(Constants, camera_pinhole_offset) == 368);
        assert!(offset_of!(Constants, camera_pos) == 376 && offset_of!(Constants, camera_up) == 388);
        assert!(offset_of!(Constants, camera_right) == 400 && offset_of!(Constants, camera_fwd) == 412);
        assert!(offset_of!(Constants, camera_near) == 424 && offset_of!(Constants, camera_far) == 428);
        assert!(offset_of!(Constants, camera_fov) == 432 && offset_of!(Constants, camera_aspect_ratio) == 436);
        assert!(offset_of!(Constants, motion_vectors_invalid_value) == 440);
        assert!(offset_of!(Constants, depth_inverted) == 444 && offset_of!(Constants, camera_motion_included) == 445);
        assert!(offset_of!(Constants, motion_vectors_3d) == 446 && offset_of!(Constants, reset) == 447);
        assert!(offset_of!(Constants, orthographic_projection) == 448);
        assert!(offset_of!(Constants, motion_vectors_dilated) == 449);
        assert!(offset_of!(Constants, motion_vectors_jittered) == 450);
        assert!(offset_of!(Constants, min_relative_linear_depth_object_separation) == 452);
        assert!(size_of::<DlssOptions>() == 88);
        assert!(offset_of!(DlssOptions, mode) == 32 && offset_of!(DlssOptions, output_width) == 36);
        assert!(offset_of!(DlssOptions, output_height) == 40 && offset_of!(DlssOptions, sharpness) == 44);
        assert!(offset_of!(DlssOptions, pre_exposure) == 48 && offset_of!(DlssOptions, exposure_scale) == 52);
        assert!(offset_of!(DlssOptions, color_buffers_hdr) == 56);
        assert!(offset_of!(DlssOptions, indicator_invert_axis_x) == 57);
        assert!(offset_of!(DlssOptions, indicator_invert_axis_y) == 58);
        assert!(offset_of!(DlssOptions, dlaa_preset) == 60 && offset_of!(DlssOptions, quality_preset) == 64);
        assert!(offset_of!(DlssOptions, balanced_preset) == 68 && offset_of!(DlssOptions, performance_preset) == 72);
        assert!(offset_of!(DlssOptions, ultra_performance_preset) == 76);
        assert!(offset_of!(DlssOptions, ultra_quality_preset) == 80);
        assert!(offset_of!(DlssOptions, use_auto_exposure) == 84);
        assert!(offset_of!(DlssOptions, alpha_upscaling_enabled) == 85);
        assert!(size_of::<DlssdOptions>() == 224 && align_of::<DlssdOptions>() == 8);
        assert!(offset_of!(DlssdOptions, mode) == 32 && offset_of!(DlssdOptions, output_width) == 36);
        assert!(offset_of!(DlssdOptions, output_height) == 40 && offset_of!(DlssdOptions, sharpness) == 44);
        assert!(offset_of!(DlssdOptions, pre_exposure) == 48 && offset_of!(DlssdOptions, exposure_scale) == 52);
        assert!(offset_of!(DlssdOptions, color_buffers_hdr) == 56);
        assert!(offset_of!(DlssdOptions, indicator_invert_axis_x) == 57);
        assert!(offset_of!(DlssdOptions, indicator_invert_axis_y) == 58);
        assert!(offset_of!(DlssdOptions, normal_roughness_mode) == 60);
        assert!(offset_of!(DlssdOptions, world_to_camera_view) == 64);
        assert!(offset_of!(DlssdOptions, camera_view_to_world) == 128);
        assert!(offset_of!(DlssdOptions, alpha_upscaling_enabled) == 192);
        assert!(offset_of!(DlssdOptions, dlaa_preset) == 196 && offset_of!(DlssdOptions, quality_preset) == 200);
        assert!(offset_of!(DlssdOptions, balanced_preset) == 204 && offset_of!(DlssdOptions, performance_preset) == 208);
        assert!(offset_of!(DlssdOptions, ultra_performance_preset) == 212);
        assert!(offset_of!(DlssdOptions, ultra_quality_preset) == 216);
        assert!(size_of::<DlssOptimalSettings>() == 64);
        assert!(offset_of!(DlssOptimalSettings, optimal_render_width) == 32);
        assert!(offset_of!(DlssOptimalSettings, optimal_render_height) == 36);
        assert!(offset_of!(DlssOptimalSettings, optimal_sharpness) == 40);
        assert!(offset_of!(DlssOptimalSettings, render_width_min) == 44);
        assert!(offset_of!(DlssOptimalSettings, render_height_min) == 48);
        assert!(offset_of!(DlssOptimalSettings, render_width_max) == 52);
        assert!(offset_of!(DlssOptimalSettings, render_height_max) == 56);
        assert!(size_of::<Preferences>() == 144);
        assert!(offset_of!(Preferences, show_console) == 32 && offset_of!(Preferences, log_level) == 36);
        assert!(offset_of!(Preferences, paths_to_plugins) == 40);
        assert!(offset_of!(Preferences, num_paths_to_plugins) == 48);
        assert!(offset_of!(Preferences, path_to_logs_and_data) == 56);
        assert!(offset_of!(Preferences, allocate_callback) == 64);
        assert!(offset_of!(Preferences, release_callback) == 72);
        assert!(offset_of!(Preferences, log_message_callback) == 80);
        assert!(offset_of!(Preferences, flags) == 88 && offset_of!(Preferences, features_to_load) == 96);
        assert!(offset_of!(Preferences, num_features_to_load) == 104);
        assert!(offset_of!(Preferences, application_id) == 108 && offset_of!(Preferences, engine) == 112);
        assert!(offset_of!(Preferences, engine_version) == 120 && offset_of!(Preferences, project_id) == 128);
        assert!(offset_of!(Preferences, render_api) == 136);
        assert!(size_of::<VulkanInfo>() == 96);
        assert!(offset_of!(VulkanInfo, device) == 32 && offset_of!(VulkanInfo, instance) == 40);
        assert!(offset_of!(VulkanInfo, physical_device) == 48);
        assert!(offset_of!(VulkanInfo, compute_queue_index) == 56);
        assert!(offset_of!(VulkanInfo, compute_queue_family) == 60);
        assert!(offset_of!(VulkanInfo, graphics_queue_index) == 64);
        assert!(offset_of!(VulkanInfo, graphics_queue_family) == 68);
        assert!(offset_of!(VulkanInfo, optical_flow_queue_index) == 72);
        assert!(offset_of!(VulkanInfo, optical_flow_queue_family) == 76);
        assert!(offset_of!(VulkanInfo, use_native_optical_flow_mode) == 80);
        assert!(offset_of!(VulkanInfo, compute_queue_create_flags) == 84);
        assert!(offset_of!(VulkanInfo, graphics_queue_create_flags) == 88);
        assert!(offset_of!(VulkanInfo, optical_flow_queue_create_flags) == 92);
        assert!(size_of::<FeatureRequirements>() == 184);
        assert!(offset_of!(FeatureRequirements, flags) == 32);
        assert!(offset_of!(FeatureRequirements, max_num_cpu_threads) == 36);
        assert!(offset_of!(FeatureRequirements, max_num_viewports) == 40);
        assert!(offset_of!(FeatureRequirements, num_required_tags) == 44);
        assert!(offset_of!(FeatureRequirements, required_tags) == 48);
        assert!(offset_of!(FeatureRequirements, os_version_detected) == 56);
        assert!(offset_of!(FeatureRequirements, os_version_required) == 68);
        assert!(offset_of!(FeatureRequirements, driver_version_detected) == 80);
        assert!(offset_of!(FeatureRequirements, driver_version_required) == 92);
        assert!(offset_of!(FeatureRequirements, vk_num_compute_queues_required) == 104);
        assert!(offset_of!(FeatureRequirements, vk_num_graphics_queues_required) == 108);
        assert!(offset_of!(FeatureRequirements, vk_num_device_extensions) == 112);
        assert!(offset_of!(FeatureRequirements, vk_device_extensions) == 120);
        assert!(offset_of!(FeatureRequirements, vk_num_instance_extensions) == 128);
        assert!(offset_of!(FeatureRequirements, vk_instance_extensions) == 136);
        assert!(offset_of!(FeatureRequirements, vk_num_features12) == 144);
        assert!(offset_of!(FeatureRequirements, vk_features12) == 152);
        assert!(offset_of!(FeatureRequirements, vk_num_features13) == 160);
        assert!(offset_of!(FeatureRequirements, vk_features13) == 168);
        assert!(offset_of!(FeatureRequirements, vk_num_optical_flow_queues_required) == 176);
        assert!(size_of::<AdapterInfo>() == 56 && offset_of!(AdapterInfo, device_luid) == 32);
        assert!(offset_of!(AdapterInfo, device_luid_size_in_bytes) == 40);
        assert!(offset_of!(AdapterInfo, vk_physical_device) == 48);
        assert!(size_of::<ViewportHandle>() == 40 && offset_of!(ViewportHandle, value) == 32);
        // (sl_dlss_g.h and sl_reflex.h of 2.14.16, measured with clang)
        assert!(size_of::<DlssgOptions>() == 120 && offset_of!(DlssgOptions, mode) == 32);
        assert!(offset_of!(DlssgOptions, num_back_buffers) == 52 && offset_of!(DlssgOptions, mvec_depth_width) == 56);
        assert!(offset_of!(DlssgOptions, color_buffer_format) == 72 && offset_of!(DlssgOptions, ui_buffer_format) == 88);
        assert!(offset_of!(DlssgOptions, on_error_callback) == 96 && offset_of!(DlssgOptions, reserved_15) == 104);
        assert!(offset_of!(DlssgOptions, queue_parallelism_mode) == 108);
        assert!(offset_of!(DlssgOptions, enable_user_interface_recomposition) == 112);
        assert!(offset_of!(DlssgOptions, dynamic_target_frame_rate) == 116);
        assert!(size_of::<DlssgState>() == 88 && offset_of!(DlssgState, status) == 40);
        assert!(offset_of!(DlssgState, num_frames_actually_presented) == 48);
        assert!(offset_of!(DlssgState, num_frames_to_generate_max) == 52 && offset_of!(DlssgState, reserved_4) == 56);
        assert!(offset_of!(DlssgState, inputs_processing_completion_fence) == 64);
        assert!(offset_of!(DlssgState, is_dynamic_mfg_supported) == 80);
        assert!(size_of::<ReflexOptions>() == 48 && offset_of!(ReflexOptions, use_markers_to_optimize) == 40);
        assert!(offset_of!(ReflexOptions, virtual_key) == 42 && offset_of!(ReflexOptions, id_thread) == 44);
        // sl-ngx's presenter (include/sl_ngx/present.h), Linux only
        #[cfg(target_os = "linux")]
        {
            use present::{Desc, Frame, Image, Stats, Window};
            assert!(size_of::<Desc>() == 48 && align_of::<Desc>() == 8);
            assert!(offset_of!(Desc, surface) == 8 && offset_of!(Desc, queue_family) == 16);
            assert!(offset_of!(Desc, device_bits) == 24 && offset_of!(Desc, width) == 28);
            assert!(offset_of!(Desc, format) == 36 && offset_of!(Desc, color_space) == 40);
            assert!(offset_of!(Desc, min_image_count) == 44);
            assert!(size_of::<Image>() == 24 && offset_of!(Image, layout) == 8 && offset_of!(Image, height) == 16);
            assert!(size_of::<Frame>() == 88 && offset_of!(Frame, frame) == 4 && offset_of!(Frame, generated) == 8);
            assert!(offset_of!(Frame, real) == 32 && offset_of!(Frame, ready) == 56);
            assert!(offset_of!(Frame, ready_value) == 64 && offset_of!(Frame, released) == 72);
            assert!(offset_of!(Frame, released_value) == 80);
            assert!(size_of::<Stats>() == 104 && offset_of!(Stats, frames_accepted) == 8);
            assert!(offset_of!(Stats, present_timing) == 56 && offset_of!(Stats, swapchains_made) == 68);
            assert!(offset_of!(Stats, copy_gpu_ms) == 80 && offset_of!(Stats, last_error) == 92);
            assert!(offset_of!(Stats, device_lost) == 96);
            assert!(size_of::<Window>() == 48 && offset_of!(Window, blocked) == 4 && offset_of!(Window, wait_ms) == 12);
            assert!(offset_of!(Window, blocks) == 16 && offset_of!(Window, presented_timeouts) == 40);
        }
        assert!(size_of::<ReflexOptions>() == 48 && offset_of!(ReflexOptions, mode) == 32);
        assert!(offset_of!(ReflexOptions, frame_limit_us) == 36 && offset_of!(ReflexOptions, use_markers_to_optimize) == 40);
        assert!(offset_of!(ReflexOptions, virtual_key) == 42 && offset_of!(ReflexOptions, id_thread) == 44);
    };

    /// `wchar_t`: one UTF-32 unit on Linux, one UTF-16 unit on Windows.
    #[cfg(target_os = "linux")]
    pub type Wide = u32;
    #[cfg(windows)]
    pub type Wide = u16;

    /// `s` as a `wchar_t` string, ended by a nul.
    pub fn wide(s: &str) -> Vec<Wide> {
        #[cfg(target_os = "linux")]
        return s.chars().map(|c| c as Wide).chain([0]).collect();
        #[cfg(windows)]
        return s.encode_utf16().chain([0]).collect();
    }

    /// The functions this module calls, with the arguments `sl.h`,
    /// `sl_dlss.h` and `sl_helpers_vk.h` give them (a C++ reference is a
    /// pointer).
    pub struct Lib {
        pub init: unsafe extern "C" fn(*const Preferences, u64) -> i32,
        pub shutdown: unsafe extern "C" fn() -> i32,
        pub is_feature_supported: unsafe extern "C" fn(u32, *const AdapterInfo) -> i32,
        pub feature_requirements: unsafe extern "C" fn(u32, *mut FeatureRequirements) -> i32,
        /// (Linux only: Windows' interposer sees the instance and device)
        #[cfg_attr(windows, allow(dead_code))]
        pub set_vulkan_info: unsafe extern "C" fn(*const VulkanInfo) -> i32,
        pub feature_function: unsafe extern "C" fn(u32, *const c_char, *mut *mut c_void) -> i32,
        pub new_frame_token: unsafe extern "C" fn(*mut FrameToken, *const u32) -> i32,
        pub set_constants: unsafe extern "C" fn(*const Constants, FrameToken, *const ViewportHandle) -> i32,
        pub set_tag_for_frame: unsafe extern "C" fn(FrameToken, *const ViewportHandle, *const ResourceTag, u32, vk::CommandBuffer) -> i32,
        pub evaluate: unsafe extern "C" fn(u32, FrameToken, *const *const Base, u32, vk::CommandBuffer) -> i32,
        pub allocate: unsafe extern "C" fn(vk::CommandBuffer, u32, *const ViewportHandle) -> i32,
        pub free: unsafe extern "C" fn(u32, *const ViewportHandle) -> i32,
        /// where the library is, for `pathsToPlugins` and its log
        pub dir: std::path::PathBuf,
        /// Windows: the interposer's `vkGetInstanceProcAddr`, the Vulkan
        /// loader the viewer's instance and device are made through, so
        /// that the library sees them made and their swapchains
        #[cfg(windows)]
        pub get_instance_proc_addr: vk::PFN_vkGetInstanceProcAddr,
        /// Linux: sl-ngx's presenter, when this sl-ngx has it
        #[cfg(target_os = "linux")]
        pub presenter: Option<present::Fns>,
        /// the library's own module, kept open for the process
        #[allow(dead_code)]
        pub handle: *mut c_void,
    }

    // SAFETY: the handle and function addresses are the process's for its
    // life (never closed); calls go through Streamline's lock in `imp`
    unsafe impl Send for Lib {}
    unsafe impl Sync for Lib {}

    /// The DLSS functions, from `slGetFeatureFunction`.
    pub struct Dlss {
        pub optimal_settings: unsafe extern "C" fn(*const DlssOptions, *mut DlssOptimalSettings) -> i32,
        pub set_options: unsafe extern "C" fn(*const ViewportHandle, *const DlssOptions) -> i32,
    }

    /// Ray Reconstruction's functions, from `slGetFeatureFunction`.
    pub struct Dlssd {
        pub optimal_settings: unsafe extern "C" fn(*const DlssdOptions, *mut DlssOptimalSettings) -> i32,
        pub set_options: unsafe extern "C" fn(*const ViewportHandle, *const DlssdOptions) -> i32,
    }

    /// Windows' frame generation, from `slGetFeatureFunction`
    /// (sl_dlss_g.h); the Reflex and PCL it runs with are [`Latency`].
    #[cfg_attr(not(windows), allow(dead_code))]
    pub struct Dlssg {
        pub set_options: unsafe extern "C" fn(*const ViewportHandle, *const DlssgOptions) -> i32,
        pub get_state: unsafe extern "C" fn(*const ViewportHandle, *mut DlssgState, *const DlssgOptions) -> i32,
    }

    /// Reflex's and PCL's functions alone, from `slGetFeatureFunction`
    /// (sl_reflex.h, sl_pcl.h; a `const FrameToken&` is the token's
    /// address, as for `slSetConstants`):
    /// Linux's sl-ngx has no `slDLSSG*` (its frame generation is evaluated,
    /// and shown by its presenter, [`present`]), and Windows' Streamline
    /// may have loaded Reflex without frame generation.
    pub struct Latency {
        pub reflex_set_options: unsafe extern "C" fn(*const ReflexOptions) -> i32,
        pub reflex_sleep: unsafe extern "C" fn(FrameToken) -> i32,
        pub pcl_set_marker: unsafe extern "C" fn(u32, FrameToken) -> i32,
    }

    /// sl-ngx's presenter (`include/sl_ngx/present.h`, MIT, sl-ngx's
    /// own, not Streamline's): frame generation shown without swapchain
    /// hooks. The application hands it a surface it does not present to,
    /// and once per rendered frame the generated frame and the rendered
    /// one; a thread of the presenter, on a queue of its own, copies and
    /// presents both, half a frame apart, with VK_NV_low_latency2 on its
    /// swapchain so that Reflex works. Found by name ([`Lib::presenter`]):
    /// an sl-ngx without it presents the prototype's way (dlss_fg.rs).
    #[cfg(target_os = "linux")]
    pub mod present {
        use ash::vk;
        use std::ffi::c_void;

        /// `SLNGX_PRESENTER_VERSION`
        pub const VERSION: u32 = 1;

        /// `SlngxPresenterDesc`
        #[repr(C)]
        pub struct Desc {
            pub version: u32,
            pub surface: vk::SurfaceKHR,
            pub queue_family: u32,
            pub queue_index: u32,
            pub device_bits: u32,
            pub width: u32,
            pub height: u32,
            pub format: vk::Format,
            pub color_space: vk::ColorSpaceKHR,
            pub min_image_count: u32,
        }

        /// `SlngxPresentImage`
        #[repr(C)]
        #[derive(Clone, Copy)]
        pub struct Image {
            pub image: vk::Image,
            pub layout: vk::ImageLayout,
            pub width: u32,
            pub height: u32,
        }

        /// `SlngxPresentFrame`
        #[repr(C)]
        pub struct Frame {
            pub version: u32,
            pub frame: u32,
            pub generated: Image,
            pub real: Image,
            pub ready: vk::Semaphore,
            pub ready_value: u64,
            pub released: vk::Semaphore,
            pub released_value: u64,
        }

        /// `SlngxPresenterStats`
        #[repr(C)]
        #[derive(Clone, Copy, Default, Debug)]
        pub struct Stats {
            pub version: u32,
            pub frames_accepted: u64,
            pub frames_skipped: u64,
            pub generated_presented: u64,
            pub real_presented: u64,
            pub generated_shown: u64,
            pub real_shown: u64,
            pub present_timing: u32,
            pub low_latency: u32,
            pub latency_reports: u32,
            pub swapchains_made: u32,
            pub width: u32,
            pub height: u32,
            pub copy_gpu_ms: f32,
            pub interval_ms: f32,
            pub present_half_ms: f32,
            pub last_error: i32,
            pub device_lost: u32,
        }

        /// The presenter's functions (`PFN_slngx*`).
        pub struct Fns {
            pub create: unsafe extern "C" fn(*const Desc, *mut *mut c_void) -> vk::Result,
            pub present: unsafe extern "C" fn(*mut c_void, *const Frame, u64) -> vk::Result,
            pub resize: unsafe extern "C" fn(*mut c_void, u32, u32),
            pub pause: unsafe extern "C" fn(*mut c_void) -> vk::Result,
            pub resume: unsafe extern "C" fn(*mut c_void),
            pub destroy: unsafe extern "C" fn(*mut c_void),
            pub get_stats: unsafe extern "C" fn(*mut c_void, *mut Stats) -> vk::Result,
            /// The pace before the input (`slngxPresenterPace`) and its
            /// numbers; None from an sl-ngx built before them.
            pub pace: Option<unsafe extern "C" fn(*mut c_void, u32, u64) -> vk::Result>,
            pub get_pace: Option<unsafe extern "C" fn(*mut c_void, *mut PaceStats) -> vk::Result>,
            /// Whether the window takes frames; None from an sl-ngx built
            /// before it.
            pub get_window: Option<unsafe extern "C" fn(*mut c_void, *mut Window) -> vk::Result>,
            /// Its question before each present, whether the window showed
            /// the last; None from an sl-ngx built before it.
            pub set_gate: Option<unsafe extern "C" fn(*mut c_void, *const Gate) -> vk::Result>,
            /// More than one generated frame for a rendered one; None from
            /// an sl-ngx built before it, which makes and shows one.
            pub multi: Option<MultiFns>,
        }

        /// Multi frame generation's functions: an sl-ngx has all of them
        /// or none.
        pub struct MultiFns {
            pub get: unsafe extern "C" fn(*mut MultiFrame) -> vk::Result,
            pub set_generated: unsafe extern "C" fn(u32, u32, u32) -> vk::Result,
            pub present: unsafe extern "C" fn(*mut c_void, *const Frames, u64) -> vk::Result,
        }

        /// `SLNGX_MULTI_VERSION`
        pub const MULTI_VERSION: u32 = 1;

        /// `SlngxMultiFrame`
        #[repr(C)]
        #[derive(Clone, Copy, Default, Debug)]
        pub struct MultiFrame {
            pub version: u32,
            pub max_generated: u32,
        }

        /// `SlngxPresentFrames`
        #[repr(C)]
        pub struct Frames {
            pub version: u32,
            pub frame: u32,
            pub generated_count: u32,
            pub generated: *const Image,
            pub real: Image,
            pub ready: vk::Semaphore,
            pub ready_value: u64,
            pub released: vk::Semaphore,
            pub released_value: u64,
        }

        /// `SLNGX_PACE_VERSION`
        pub const PACE_VERSION: u32 = 1;

        /// `SlngxPresenterPaceStats`
        #[repr(C)]
        #[derive(Clone, Copy, Default, Debug)]
        pub struct PaceStats {
            pub version: u32,
            pub pacing: u32,
            pub queued_ms: f32,
            pub idle_ms: f32,
            pub ready_wait_ms: f32,
            pub paced_frames: u64,
            pub pace_timeouts: u64,
        }

        /// `SLNGX_WINDOW_VERSION`
        pub const WINDOW_VERSION: u32 = 1;

        /// `SlngxPresenterWindow`
        #[repr(C)]
        #[derive(Clone, Copy, Default, Debug)]
        pub struct Window {
            pub version: u32,
            pub blocked: u32,
            pub waiting_for: u32,
            pub wait_ms: f32,
            pub blocks: u64,
            pub frames_dropped: u64,
            pub image_timeouts: u64,
            pub presented_timeouts: u64,
        }

        /// `SLNGX_GATE_VERSION`
        pub const GATE_VERSION: u32 = 1;

        /// `SlngxPresentGate`
        #[repr(C)]
        pub struct Gate {
            pub version: u32,
            pub user: *mut c_void,
            pub shown: unsafe extern "C" fn(*mut c_void, u64) -> u32,
            pub present: unsafe extern "C" fn(*mut c_void),
        }
    }

    /// The library the user put in the folder: sl-ngx built on their
    /// machine (Linux), NVIDIA's signed Streamline (Windows).
    #[cfg(target_os = "linux")]
    pub const SHIM: &str = "libsl_ngx.so";
    #[cfg(windows)]
    pub const SHIM: &str = "sl.interposer.dll";

    /// What the user runs to set DLSS up (docs/DLSS.md).
    pub const SETUP: &str = crate::DLSS_SETUP;

    /// Opens the library at `path`, or says why not.
    ///
    /// # Safety
    /// Loading runs the library's initialisers: `path` is the user's
    /// Streamline library (`SHIM`), nothing else.
    #[cfg(target_os = "linux")]
    unsafe fn open(path: &std::path::Path) -> Result<*mut c_void, String> {
        let file = std::ffi::CString::new(path.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
        // SAFETY: `file` is a nul-ended path; the library is the user's
        // own, opened once and never closed.
        let handle = unsafe { libc::dlopen(file.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if !handle.is_null() {
            return Ok(handle);
        }
        // SAFETY: dlerror's string, when there is one, lives until the next
        // dl call on this thread; it is copied at once.
        let why = unsafe { libc::dlerror() };
        Err(if why.is_null() {
            String::from("no reason given")
        } else {
            // SAFETY: non-null, nul-ended (above)
            unsafe { CStr::from_ptr(why) }.to_string_lossy().into_owned()
        })
    }

    /// # Safety
    /// Loading runs the library's initialisers: `path` is the user's
    /// Streamline library (`SHIM`), nothing else.
    #[cfg(windows)]
    unsafe fn open(path: &std::path::Path) -> Result<*mut c_void, String> {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::System::LibraryLoader::{LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW};
        // the altered search path is defined for an absolute path only
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let file: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: `file` is a nul-ended UTF-16 path; the altered search path
        // finds the library's own plugins beside it. Opened once, never
        // freed.
        let handle = unsafe { LoadLibraryExW(file.as_ptr(), std::ptr::null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
        if handle.is_null() {
            Err(std::io::Error::last_os_error().to_string())
        } else {
            Ok(handle)
        }
    }

    /// The address of `name` in the library `open` gave, or null.
    ///
    /// # Safety
    /// `handle` is a library `open` gave, never closed.
    pub unsafe fn symbol(handle: *mut c_void, name: &CStr) -> *mut c_void {
        #[cfg(target_os = "linux")]
        // SAFETY: `handle` is a live dlopen handle, `name` nul-ended
        return unsafe { libc::dlsym(handle, name.as_ptr()) };
        #[cfg(windows)]
        // SAFETY: `handle` is a live module handle, `name` nul-ended ASCII
        return unsafe { windows_sys::Win32::System::LibraryLoader::GetProcAddress(handle, name.as_ptr().cast()) }
            .map_or(std::ptr::null_mut(), |f| f as *mut c_void);
    }

    /// `p`, an address the library gave for a function, as the pointer type
    /// `F` its header gives that function, or `None` for null.
    ///
    /// # Safety
    /// `F` is that function pointer type.
    unsafe fn as_fn<F: Copy>(p: *mut c_void) -> Option<F> {
        // (a function pointer type is always an address wide: this only
        // refuses a wrong `F` instead of reading past `p`)
        if p.is_null() || std::mem::size_of::<F>() != std::mem::size_of::<usize>() {
            return None;
        }
        // SAFETY: a non-null address read as the pointer type the header
        // gives it (the caller's contract), of the same size (checked)
        Some(unsafe { std::mem::transmute_copy(&p) })
    }

    static LIB: std::sync::OnceLock<Option<Lib>> = std::sync::OnceLock::new();

    /// The library, when [`lib`] has loaded it.
    pub fn loaded() -> Option<&'static Lib> {
        LIB.get().and_then(Option::as_ref)
    }

    /// The library in the user's folder, opened once and kept for the life
    /// of the process.
    pub fn lib(dir: &str) -> Option<&'static Lib> {
        // SAFETY: the library is opened once and never closed (`open`), so
        // the handle and every address taken from it live for the process
        LIB.get_or_init(|| unsafe {
            let dir = std::path::absolute(dir).unwrap_or_else(|_| std::path::PathBuf::from(dir));
            // Linux: this viewer's sl-ngx by its commit, else the one the
            // install left (older: what it lacks falls back, `Lib`'s
            // optional parts)
            #[cfg(target_os = "linux")]
            let path = Some(dir.join(super::versioned_shim()))
                .filter(|p| p.is_file())
                .unwrap_or_else(|| dir.join(SHIM));
            #[cfg(not(target_os = "linux"))]
            let path = dir.join(SHIM);
            let handle = match open(&path) {
                Ok(handle) => handle,
                Err(why) => {
                    log::error!(
                        "DLSS: {} did not load ({why}). Run {SETUP} to set it up \
                         (docs/DLSS.md): FSR draws",
                        path.display()
                    );
                    return None;
                }
            };
            /// # Safety
            /// `F` is the function pointer type the headers give `name`;
            /// `handle` as `symbol` asks.
            unsafe fn sym<F: Copy>(handle: *mut c_void, name: &CStr) -> Option<F> {
                // SAFETY: as the caller's contract says
                let f = unsafe { as_fn(symbol(handle, name)) };
                if f.is_none() {
                    log::error!("DLSS: {SHIM} has no {name:?}: FSR draws");
                }
                f
            }
            log::info!("DLSS: the user's {} is loaded", path.display());
            Some(Lib {
                init: sym(handle, c"slInit")?,
                shutdown: sym(handle, c"slShutdown")?,
                is_feature_supported: sym(handle, c"slIsFeatureSupported")?,
                feature_requirements: sym(handle, c"slGetFeatureRequirements")?,
                set_vulkan_info: sym(handle, c"slSetVulkanInfo")?,
                feature_function: sym(handle, c"slGetFeatureFunction")?,
                new_frame_token: sym(handle, c"slGetNewFrameToken")?,
                set_constants: sym(handle, c"slSetConstants")?,
                set_tag_for_frame: sym(handle, c"slSetTagForFrame")?,
                evaluate: sym(handle, c"slEvaluateFeature")?,
                allocate: sym(handle, c"slAllocateResources")?,
                free: sym(handle, c"slFreeResources")?,
                #[cfg(windows)]
                get_instance_proc_addr: sym(handle, c"vkGetInstanceProcAddr")?,
                // SAFETY: the types present.h gives these names
                #[cfg(target_os = "linux")]
                presenter: (|| {
                    let fns = present::Fns {
                        create: as_fn(symbol(handle, c"slngxPresenterCreate"))?,
                        present: as_fn(symbol(handle, c"slngxPresent"))?,
                        resize: as_fn(symbol(handle, c"slngxPresenterResize"))?,
                        pause: as_fn(symbol(handle, c"slngxPresenterPause"))?,
                        resume: as_fn(symbol(handle, c"slngxPresenterResume"))?,
                        destroy: as_fn(symbol(handle, c"slngxPresenterDestroy"))?,
                        get_stats: as_fn(symbol(handle, c"slngxPresenterGetStats"))?,
                        pace: as_fn(symbol(handle, c"slngxPresenterPace")),
                        get_pace: as_fn(symbol(handle, c"slngxPresenterGetPace")),
                        get_window: as_fn(symbol(handle, c"slngxPresenterGetWindow")),
                        set_gate: as_fn(symbol(handle, c"slngxPresenterSetGate")),
                        multi: (|| {
                            Some(present::MultiFns {
                                get: as_fn(symbol(handle, c"slngxGetMultiFrame"))?,
                                set_generated: as_fn(symbol(handle, c"slngxSetGeneratedFrame"))?,
                                present: as_fn(symbol(handle, c"slngxPresentMulti"))?,
                            })
                        })(),
                    };
                    if fns.pace.is_none() {
                        log::info!(
                            "DLSS: this {SHIM} has no pace: frames read their input a presenter period early (rebuild it with {SETUP})"
                        );
                    }
                    Some(fns)
                })()
                .or_else(|| {
                    log::info!(
                        "DLSS: this {SHIM} has no presenter: frame generation presents the prototype's way (rebuild it with {SETUP})"
                    );
                    None
                }),
                dir,
                handle,
            })
        })
        .as_ref()
    }

    impl Lib {
        /// The DLSS functions, asked of the library each time (its answer
        /// can change once a device is set).
        ///
        /// # Safety
        /// Called under Streamline's lock, after `slInit`.
        pub unsafe fn dlss(&self) -> Result<Dlss, String> {
            // SAFETY: the types sl_dlss.h gives these two names; the
            // caller's contract
            unsafe {
                Ok(Dlss {
                    optimal_settings: self.function(FEATURE_DLSS, c"slDLSSGetOptimalSettings")?,
                    set_options: self.function(FEATURE_DLSS, c"slDLSSSetOptions")?,
                })
            }
        }

        /// Ray Reconstruction's functions, as [`Lib::dlss`].
        ///
        /// # Safety
        /// As [`Lib::dlss`].
        pub unsafe fn dlssd(&self) -> Result<Dlssd, String> {
            // SAFETY: the types sl_dlss_d.h gives these two names; the
            // caller's contract
            unsafe {
                Ok(Dlssd {
                    optimal_settings: self.function(FEATURE_DLSS_RR, c"slDLSSDGetOptimalSettings")?,
                    set_options: self.function(FEATURE_DLSS_RR, c"slDLSSDSetOptions")?,
                })
            }
        }

        /// Windows' frame generation functions, as [`Lib::dlss`].
        ///
        /// # Safety
        /// As [`Lib::dlss`].
        #[cfg_attr(not(windows), allow(dead_code))]
        pub unsafe fn dlssg(&self) -> Result<Dlssg, String> {
            // SAFETY: the types sl_dlss_g.h gives these names; the
            // caller's contract
            unsafe {
                Ok(Dlssg {
                    set_options: self.function(FEATURE_DLSS_G, c"slDLSSGSetOptions")?,
                    get_state: self.function(FEATURE_DLSS_G, c"slDLSSGGetState")?,
                })
            }
        }

        /// Reflex's and PCL's functions, as [`Lib::dlss`].
        ///
        /// # Safety
        /// As [`Lib::dlss`].
        pub unsafe fn latency(&self) -> Result<Latency, String> {
            // SAFETY: the types sl_reflex.h and sl_pcl.h give these
            // names; the caller's contract
            unsafe {
                Ok(Latency {
                    reflex_set_options: self.function(FEATURE_REFLEX, c"slReflexSetOptions")?,
                    reflex_sleep: self.function(FEATURE_REFLEX, c"slReflexSleep")?,
                    pcl_set_marker: self.function(FEATURE_PCL, c"slPCLSetMarker")?,
                })
            }
        }

        /// `feature`'s function `name`, as the pointer type `F`.
        ///
        /// # Safety
        /// `F` is the type the headers give `name`; under Streamline's
        /// lock, after `slInit`.
        unsafe fn function<F: Copy>(&self, feature: u32, name: &CStr) -> Result<F, String> {
            let mut f = std::ptr::null_mut();
            // SAFETY: `name` nul-ended, `f` lives through the call
            check(unsafe { (self.feature_function)(feature, name.as_ptr(), &mut f) })
                .map_err(|e| format!("slGetFeatureFunction({name:?}): {e}"))?;
            // SAFETY: the caller's contract
            unsafe { as_fn(f) }.ok_or_else(|| format!("{name:?} came back null"))
        }
    }

    /// The library's log, into the viewer's.
    pub unsafe extern "C" fn log_message(kind: u32, msg: *const c_char) {
        if msg.is_null() {
            return;
        }
        // SAFETY: the library passes a nul-ended message
        let text = unsafe { CStr::from_ptr(msg) }.to_string_lossy();
        let text = text.trim_end();
        // (NVIDIA's Streamline writes a failure at every frame it repeats;
        // sl-ngx counts its own)
        let mut again = String::new();
        if cfg!(windows) && matches!(kind, LOG_ERROR | LOG_WARN) {
            static REPEATS: std::sync::Mutex<super::LogRepeats> = std::sync::Mutex::new(super::LogRepeats::new());
            let mut repeats = REPEATS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            match repeats.seen(text, std::time::Instant::now()) {
                None => return,
                Some(1) => {}
                Some(n) => again = format!(" ({n} times)"),
            }
        }
        match kind {
            LOG_ERROR => log::error!("DLSS (Streamline): {text}{again}"),
            LOG_WARN => log::warn!("DLSS (Streamline): {text}{again}"),
            _ => log::info!("DLSS (Streamline): {text}"),
        }
    }
}

#[cfg(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64"))))]
mod imp {
    use super::sl;
    use super::{Frame, Inputs};
    use crate::device_lost::DeviceLost;
    use ash::vk;
    use std::ffi::{CStr, CString};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
    use wgpu::hal::api::Vulkan;

    /// Streamline application id of this local build (any fixed UUID).
    const PROJECT_ID: &CStr = c"5b0c4a8e-6f1d-4d7a-9a52-3e1f0c2d7b91";
    const MOTION_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;
    const OUTPUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
    /// Ray Reconstruction's albedo guides, and its normals with roughness
    const GUIDE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
    const NORMAL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
    /// The viewer's exposure, one float (the automatic exposure's state)
    const EXPOSURE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
    /// The file the user downloads starts with this (a version follows on
    /// Linux).
    #[cfg(target_os = "linux")]
    const SNIPPET: &str = "libnvidia-ngx-dlss.so";
    #[cfg(windows)]
    const SNIPPET: &str = "nvngx_dlss.dll";

    /// The last instance was made with the DLSS extensions.
    static INSTANCE: AtomicBool = AtomicBool::new(false);
    /// The last instance was made with Ray Reconstruction's instance
    /// extensions too ([`rr_instance_extensions`]): without them, its
    /// devices open for super resolution alone ([`request_device`]).
    static RR_INSTANCE: AtomicBool = AtomicBool::new(false);
    /// The last device opened with the DLSS extensions, and its adapter (Streamline
    /// takes the textures through it). A renderer made after a device loss
    /// opens another: one opened the usual way empties this.
    static OPENED: Mutex<Option<(wgpu::Adapter, wgpu::Device)>> = Mutex::new(None);
    /// Streamline, started on one device at a time, held while it is called.
    static STARTED: Mutex<Option<Started>> = Mutex::new(None);
    /// Counts Streamline's starts: a feature belongs to the start that made it.
    static STARTS: AtomicU64 = AtomicU64::new(0);
    /// DLSS was wanted and FSR draws instead: Streamline would not start, make
    /// the feature or evaluate it (the log says why). Cleared by the next
    /// feature made, and when a device opens (its own tries are what
    /// counts). What Preferences shows ([`support`]).
    static FAILED: AtomicBool = AtomicBool::new(false);
    /// [`FAILED`] stands for DLSS's refusal to start ([`refusal_shown`]),
    /// the device's, not a view's: then any view that makes a feature or
    /// draws clears it (with VR drawing, only the eyes do, and they do not
    /// report their own failures), not only the main view. Over when Streamline
    /// starts, or when the main view reports a failure of its own
    /// ([`failed`]): a view's failure is cleared only by that view.
    static REFUSAL: AtomicBool = AtomicBool::new(false);
    /// The device open now was opened without Streamline: Streamline's lock was still
    /// held on the device before it, by a thread in a Streamline call that did
    /// not return after a device loss ([`let_go`]), or a render thread
    /// was left behind ([`LEFT_BEHIND`]). Nothing of Streamline is touched until
    /// another device opens.
    static BUSY: AtomicBool = AtomicBool::new(false);
    /// A render thread was left behind, still in a GPU or OpenXR call,
    /// when its renderer closed ([`left_behind`]): its backend, and the
    /// DLSS in it, are not dropped while it is out, and it may still record and submit
    /// an evaluate when the call returns. Streamline's start on a device that
    /// works is left as it is, never ended ([`let_go`]): ending it releases
    /// the features that thread may still use (`end` waits only for the
    /// queue, which can be idle while the thread is blocked elsewhere).
    /// Cleared when that thread returns after all and its renderer closes
    /// ([`closing`], which ends the start then).
    /// Every device opened beside that start opens without Streamline ([`BUSY`]),
    /// and no new instance asks Streamline for its extensions ([`idle`]). Nothing
    /// started, or a start on a lost device (`with_started` refuses that
    /// thread's calls there, and it is abandoned as after any loss), keeps
    /// nothing from the next device, and the flag is cleared then
    /// ([`let_go`]): Streamline starts there as usual, never on
    /// the device of the thread left behind (`with_started` starts Streamline only on
    /// the device opened now).
    static LEFT_BEHIND: AtomicBool = AtomicBool::new(false);
    /// The probe of the window's instance ([`idle`] in [`instance`]) found
    /// Streamline's lock held: a device opened from that instance shows [`BUSY`]
    /// too, even when the stuck call returned before the device opened
    /// (that instance has no DLSS extensions, so DLSS would read as the
    /// driver's refusal).
    static PROBE_BUSY: AtomicBool = AtomicBool::new(false);
    /// The same for the VR headset's instance ([`xr_instance_extensions`]).
    /// Apart from the window's: the two instances live side by side (the
    /// window's stays while VR runs), so a headset probe that found Streamline
    /// busy must not mark the window's next device, made from an instance
    /// that has the DLSS extensions, and the reverse.
    static XR_PROBE_BUSY: AtomicBool = AtomicBool::new(false);
    /// Counts the devices opened (by [`request_device`], or for a headset,
    /// [`opened_for_xr`]): what a refused start is kept for.
    static OPENS: AtomicU64 = AtomicU64::new(0);
    /// The [`OPENS`] at which Streamline refused to start (0: none). The same
    /// device refuses again, so asking at every target rebuild would only
    /// cost a start and an error in the log each time; a new device, or
    /// [`retry`], asks again.
    static REFUSED: AtomicU64 = AtomicU64::new(0);
    /// The last device was opened for a VR headset (OpenXR picks its
    /// extensions, not Streamline): DLSS is not offered until another opens.
    static XR: AtomicBool = AtomicBool::new(false);
    /// Counts the user's asks to try DLSS again (Preferences' button):
    /// each renderer compares it with the one it last saw
    /// ([`retry_asked`]).
    static RETRIES: AtomicU64 = AtomicU64::new(0);

    /// Streamline refused to start on the device open now: [`FAILED`] for
    /// Preferences whichever view met it ([`REFUSAL`]).
    fn refusal_shown() {
        REFUSAL.store(true, Ordering::Relaxed);
        FAILED.store(true, Ordering::Relaxed);
    }

    /// A feature made or a frame drawn by a view (`report`: the main
    /// view's): what Preferences shows is no failure, unless the failure
    /// shown is another view's own ([`REFUSAL`]).
    fn working(report: bool) {
        if REFUSAL.swap(false, Ordering::Relaxed) || report {
            FAILED.store(false, Ordering::Relaxed);
        }
    }

    /// DLSS failed in a view, after Streamline started (no feature, an evaluate
    /// that failed, the video memory): logged, and with `report` (the
    /// main view) [`FAILED`] for Preferences, a failure of its own, not
    /// Streamline's refusal any more ([`REFUSAL`]). Without `report` (an external
    /// renderer, the second camera's or an eye of VR, or a snapshot's
    /// targets) only the log: that renderer draws FSR alone, and what
    /// Preferences shows stays the main view's.
    ///
    /// The main view's frame generation runs on its DLSS: its feature goes
    /// too ([`FG_DROP`]). A DLSS made again after one failed evaluate, or
    /// without Ray Reconstruction, fails nothing here and keeps it.
    fn failed(e: &str, report: bool) {
        log::error!("DLSS: {e}: FSR draws");
        if report {
            REFUSAL.store(false, Ordering::Relaxed);
            FAILED.store(true, Ordering::Relaxed);
            if FG_VIEWPORT.load(Ordering::Relaxed) {
                FG_DROP.store(true, Ordering::Relaxed);
            }
        }
    }

    /// The video memory refused DLSS's resources `when` (renderer.rs: a
    /// pipeline, buffer or bind group of [`Dlss::new`] or of the post
    /// pass): FSR draws, and with `report` (not an external renderer)
    /// Preferences says DLSS failed, as for any failure of the view.
    pub(crate) fn refused_memory(when: &str, report: bool) {
        failed(&format!("refused by the video memory {when}"), report);
    }

    /// Ray Reconstruction could not be made, or the video memory refused
    /// its guides: [`rr_ready`] turns false, the renderer builds its
    /// pipelines again without the guides, and super resolution draws (at
    /// once when only the guides were refused, `Dlss::new`; FSR until the
    /// rebuild when Streamline refused the feature). Kept until the next
    /// device ([`opening_device`]), Preferences' retry ([`retry`]) or
    /// another model ([`rr_retry`]), so a resize does not try it again.
    /// Without `report` (an external renderer, which never draws Ray
    /// Reconstruction: it traces nothing, `rt_shadows::traced`) only the
    /// log, and the main view's [`rr_ready`] stays as it was.
    fn rr_refused(e: &str, report: bool) {
        if report {
            RR_REFUSED.store(true, Ordering::Relaxed);
        }
        log::error!("DLSS: Ray Reconstruction: {e}: super resolution draws instead");
    }

    struct Started {
        device: wgpu::Device,
        /// which start of DLSS this is ([`STARTS`])
        start: u64,
        /// the viewports made on it and not yet freed, one per feature,
        /// each with its feature (super resolution's or Ray
        /// Reconstruction's)
        viewports: Vec<(u32, u32)>,
        /// Linux: frame generation's own viewport ([`Dlss::generate`]),
        /// beside the upscalers' and outliving them: a DLSS made again at
        /// the same size (a photo's, an evaluate that failed once) no
        /// longer makes NGX create frame generation's feature again.
        /// Freed as [`fg_let_go`] says (off, its images refused, the render
        /// targets short of memory, the window's DLSS failed) and with the
        /// start ([`end`]); made again only through [`fg_room_for`].
        fg: Option<FgViewport>,
        /// the loss of the device, as its renderer sees it
        /// (device_lost.rs): set by the device-lost callback itself,
        /// without the lock, so a renderer stuck in a Streamline call or
        /// left behind still has it; nothing more runs on a lost device
        lost: DeviceLost,
        /// Linux: sl-ngx's presenter running on this start ([`Presenter`]),
        /// and how many pauses hold it ([`pause_presenter`]). slShutdown,
        /// and slSetVulkanInfo with another device, end it under the lock.
        #[cfg(target_os = "linux")]
        presenter: Option<usize>,
        #[cfg(target_os = "linux")]
        presenter_pauses: u32,
    }

    /// Frame generation's viewport ([`Started::fg`]), and the size NGX made
    /// its feature for, once an evaluate that made it succeeded.
    struct FgViewport {
        id: u32,
        made: Option<FgShape>,
        /// an evaluate ran on it, so sl-ngx may hold a feature for it
        /// (also after a failed one: sl-ngx can make the feature, then
        /// fail its evaluate)
        live: bool,
    }

    /// What sl-ngx makes frame generation's feature again for: the
    /// display size and format of the frame it reads, and the render size
    /// of its depth and motion (sl_ngx.cpp `evaluateFg`).
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    struct FgShape {
        size: (u32, u32),
        format: wgpu::TextureFormat,
        render: (u32, u32),
    }

    /// A frame generation viewport may be held by the start
    /// ([`Started::fg`]): [`fg_let_go`] takes the lock only then.
    static FG_VIEWPORT: AtomicBool = AtomicBool::new(false);

    /// Frame generation's feature is not made for want of video memory
    /// ([`fg_room_for`]): said once as it is held, once as it is made;
    /// kept through a resize ([`fg_let_go`]).
    static FG_HELD: AtomicBool = AtomicBool::new(false);

    /// Frame generation's feature waits for a reading of the video memory
    /// ([`super::FgRoom::Waiting`]): said in the debug log.
    static FG_WAITING: AtomicBool = AtomicBool::new(false);

    /// The window's DLSS failed for its size, the video memory's refusal
    /// among the causes ([`failed`]): frame generation's feature goes too
    /// ([`fg_let_go`]), as it went with the upscaler's viewport before it
    /// had its own, and is made again (memory allowing) with DLSS. Kept
    /// until the feature is given back.
    static FG_DROP: AtomicBool = AtomicBool::new(false);

    /// Frame generation's state forgotten with its start ([`end`],
    /// [`opening_device`]): its viewport went with it, and a hold belongs
    /// to that start.
    fn fg_forget() {
        FG_VIEWPORT.store(false, Ordering::Relaxed);
        FG_HELD.store(false, Ordering::Relaxed);
        FG_WAITING.store(false, Ordering::Relaxed);
        FG_DROP.store(false, Ordering::Relaxed);
    }

    /// The window's DLSS failed: its frame generation's feature is to go
    /// ([`FG_DROP`]); read by the renderer's window frames until
    /// [`fg_let_go`] gives it back.
    pub(crate) fn fg_dropped() -> bool {
        FG_DROP.load(Ordering::Relaxed)
    }

    /// Frame generation's feature is held for want of video memory
    /// ([`fg_room_for`]): Preferences says so, and the crash reports do
    /// not count it as running, its feature not made.
    pub(crate) fn fg_held_for_memory() -> bool {
        FG_HELD.load(Ordering::Relaxed)
    }

    /// Frame generation's feature waits for a reading of the video memory
    /// ([`fg_room_for`]): none is made yet, and the crash reports do not
    /// count it as running until the evaluate that makes it.
    pub(crate) fn fg_waiting_for_memory() -> bool {
        FG_WAITING.load(Ordering::Relaxed)
    }

    /// Frees frame generation's viewport `fg`, taken from the start
    /// `start`, once the frames submitted so far are done, where the device
    /// is polled (never under the lock: the callback takes it).
    fn fg_free_after(queue: &wgpu::Queue, lib: &'static sl::Lib, start: u64, lost: DeviceLost, fg: FgViewport, why: &'static str) {
        queue.on_submitted_work_done(move || {
            if lost.get() {
                return;
            }
            let held = started();
            if !held.as_ref().is_some_and(|st| st.start == start && !st.lost.get()) {
                return;
            }
            let handle = sl::ViewportHandle::new(fg.id);
            // SAFETY: frame generation's viewport of the running start,
            // taken from it (no evaluate names it again), its frames done;
            // under the lock
            match sl::check(unsafe { (lib.free)(sl::FEATURE_DLSS_G, &handle) }) {
                Ok(()) => log::info!("DLSS frame generation: {why}, its feature given back"),
                Err(e) => log::error!("DLSS: freeing frame generation: {e}"),
            }
        });
    }

    /// Whether NGX may make frame generation's feature for a window of
    /// `size` now (Windows: whether Streamline may be asked for it),
    /// with `room` ([`super::fg_room`]): a reading begun after the last
    /// targets, DLSS feature or images made, whose room holds what it
    /// takes ([`super::fg_fits`]). NVIDIA's library crashed making it with
    /// the memory full (a photo's tiles refused, 58 MB free). Waiting for
    /// that reading is said nowhere; a hold is logged once, and once more
    /// as it is made again, after the evaluate that made it
    /// ([`fg_made_again`]).
    fn fg_room_for(size: (u32, u32), room: super::FgRoom) -> bool {
        // (the wait in the debug log alone: each creation has one)
        if room == super::FgRoom::Waiting {
            if !FG_WAITING.swap(true, Ordering::Relaxed) {
                log::debug!("DLSS frame generation: waits for a reading of the video memory begun after what was made");
            }
            return false;
        }
        if FG_WAITING.swap(false, Ordering::Relaxed) {
            log::debug!("DLSS frame generation: the reading came ({room:?})");
        }
        let super::FgRoom::Free(free) = room else {
            return true;
        };
        let need = super::fg_need(size);
        if super::fg_fits(Some(free), need) {
            return true;
        }
        if !FG_HELD.swap(true, Ordering::Relaxed) {
            log::warn!(
                "DLSS frame generation: not made for {}x{}: {} MB of video memory free, about {} MB needed; \
                 the frames as drawn alone until there is room",
                size.0,
                size.1,
                free >> 20,
                need >> 20
            );
        }
        false
    }

    /// A feature made after a hold ([`fg_room_for`]), with `room` read
    /// before it: said once.
    fn fg_made_again(room: super::FgRoom) {
        if FG_HELD.swap(false, Ordering::Relaxed) {
            let free = match room {
                super::FgRoom::Free(free) => free >> 20,
                _ => 0,
            };
            log::info!("DLSS frame generation: made again ({free} MB of video memory free before it)");
        }
    }

    /// sl-ngx's multi frame generation, None from one built before it. On
    /// Windows Streamline is told the count at the present (`fg_present`).
    #[cfg(target_os = "linux")]
    fn multi_fns(lib: &sl::Lib) -> Option<&sl::present::MultiFns> {
        lib.presenter.as_ref()?.multi.as_ref()
    }

    /// Frame generation's feature given back, `why` (for the log): once
    /// frame generation is off (`RenderSettings::frame_generation`), its
    /// images were refused, the render targets were short of memory, the
    /// window's DLSS failed ([`fg_dropped`]), or the window was resized;
    /// after the frames
    /// submitted so far (the last that evaluated it among them), where the
    /// device is polled. Kept while it is only paused (the window behind
    /// another workspace) and through a DLSS made again at the same size.
    /// Each frame of the window while one holds; nothing to do, nothing
    /// locked, once given back. Never from a renderer on a lost device.
    /// A hold for video memory goes with it, but for a resize
    /// ([`super::FG_RESIZED`]). False when Streamline's lock was busy:
    /// nothing was done, and the caller asks again next frame (renderer.rs
    /// `fg_release_owed`).
    pub(crate) fn fg_let_go(device: &wgpu::Device, queue: &wgpu::Queue, why: &'static str) -> bool {
        // (a hold for video memory kept through a resize, `fg_hold_kept`)
        let keep_hold = super::fg_hold_kept(why);
        if !FG_VIEWPORT.load(Ordering::Relaxed) {
            if !keep_hold {
                FG_HELD.store(false, Ordering::Relaxed);
            }
            FG_DROP.store(false, Ordering::Relaxed);
            return true;
        }
        let Some(lib) = sl::loaded() else {
            return true;
        };
        // (never waited for: a thread left inside a Streamline call on a
        // lost device may hold it for good, `let_go`; tried again next
        // frame, `FG_DROP` kept for it)
        let mut held = match STARTED.try_lock() {
            Ok(held) => held,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return false,
        };
        // (a start of another device: its flags and viewport are its own,
        // left as they are; a lost one's viewport goes with it, `end`)
        if held.as_ref().is_some_and(|st| !same(&st.device, device)) {
            return true;
        }
        FG_VIEWPORT.store(false, Ordering::Relaxed);
        if !keep_hold {
            FG_HELD.store(false, Ordering::Relaxed);
        }
        FG_DROP.store(false, Ordering::Relaxed);
        let Some(st) = held.as_mut().filter(|st| !st.lost.get()) else {
            return true;
        };
        let Some(fg) = st.fg.take() else {
            return true;
        };
        let (start, lost) = (st.start, st.lost.clone());
        drop(held);
        fg_free_after(queue, lib, start, lost, fg, why);
        true
    }

    /// The lock, also after a panic under it (the state is plain values).
    fn started() -> std::sync::MutexGuard<'static, Option<Started>> {
        STARTED.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn opened() -> std::sync::MutexGuard<'static, Option<(wgpu::Adapter, wgpu::Device)>> {
        OPENED.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// `AURORA_DLSS` for a test: `0` or `off` keeps DLSS and Streamline out
    /// entirely, anything else turns DLSS on whatever the setting; unset or
    /// empty, None.
    fn forced() -> Option<bool> {
        static ON: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
        *ON.get_or_init(|| {
            let v = std::env::var("AURORA_DLSS").ok()?;
            let v = v.trim();
            (!v.is_empty()).then_some(!matches!(v, "0" | "off"))
        })
    }

    /// DLSS draws the FSR frames: the setting (`RenderSettings::dlss`),
    /// unless `AURORA_DLSS` says otherwise.
    pub(crate) fn wanted(setting: bool) -> bool {
        forced().unwrap_or(setting)
    }

    pub(crate) fn nr_set_config(cfg: crate::DlssNrConfig) {
        #[cfg(windows)]
        super::dlss_nr::set_config(cfg);
        #[cfg(not(windows))]
        let _ = cfg;
    }

    pub(crate) fn nr_status() -> crate::DlssNrStatus {
        #[cfg(windows)]
        {
            super::dlss_nr::status()
        }
        #[cfg(not(windows))]
        {
            crate::DlssNrStatus::Unavailable
        }
    }

    pub(crate) fn nr_retry() {
        #[cfg(windows)]
        super::dlss_nr::retry();
    }

    pub(crate) fn nr_wanted(setting: bool) -> bool {
        #[cfg(windows)]
        {
            super::dlss_nr::wanted(setting)
        }
        #[cfg(not(windows))]
        {
            let _ = setting;
            false
        }
    }

    /// DLSS frame generation is asked for: the setting
    /// (`RenderSettings::dlss_fg`), unless `AURORA_DLSS_FG` says otherwise.
    /// Linux's sl-ngx (a prototype) and Windows' Streamline.
    pub(crate) fn fg_wanted(setting: bool) -> bool {
        cfg!(any(target_os = "linux", windows)) && fg_forced().unwrap_or(setting)
    }

    /// Windows: frame generation is wanted at the next `slInit` (the
    /// setting as the renderer is made, [`set_fg_at_start`]). Streamline
    /// loads its plugin then or not at all, and while it is loaded every
    /// window's swapchain goes through its proxy, which costs a copy and a
    /// queue even with frame generation off (DLSS-G guide §18).
    #[cfg(windows)]
    static FG_AT_START: AtomicBool = AtomicBool::new(false);

    /// Windows: the `slInit` in effect loaded frame generation
    /// ([`FG_AT_START`] then).
    #[cfg(windows)]
    static FG_LOADED: AtomicBool = AtomicBool::new(false);

    /// Windows: an `slInit` of this process was asked to load frame
    /// generation, even one shut down since, or one that failed: a failed
    /// start only keeps a device more at exit ([`fg_ever_loaded`]).
    #[cfg(windows)]
    static FG_EVER_LOADED: AtomicBool = AtomicBool::new(false);

    /// Windows: whether Streamline was ever asked to load frame generation in
    /// this process: the device then stays to the process at the viewer's
    /// exit once a window outside had a swapchain, as it does by itself after
    /// a render thread was left behind (`outside::device_kept_at_exit`).
    #[cfg(windows)]
    pub(crate) fn fg_ever_loaded() -> bool {
        FG_EVER_LOADED.load(Ordering::Relaxed)
    }

    /// The frame generation setting as the renderer is made: on Windows,
    /// whether Streamline loads frame generation at its start.
    pub(crate) fn set_fg_at_start(setting: bool) {
        #[cfg(windows)]
        FG_AT_START.store(fg_wanted(setting), Ordering::Relaxed);
        #[cfg(not(windows))]
        let _ = setting;
    }

    /// The setting `setting` asks for what only a restart gives: on
    /// Windows, frame generation loaded or let go (Streamline loads it at
    /// its start).
    pub(crate) fn fg_restart(setting: bool) -> bool {
        #[cfg(windows)]
        {
            INITED.load(Ordering::Relaxed) && fg_wanted(setting) != FG_LOADED.load(Ordering::Relaxed)
        }
        #[cfg(not(windows))]
        {
            let _ = setting;
            false
        }
    }

    /// `AURORA_DLSS_FG` for a test: `1` turns frame generation on whatever
    /// the setting, `0` or `off` keeps it out; unset or empty, None.
    fn fg_forced() -> Option<bool> {
        static ON: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
        *ON.get_or_init(|| {
            let v = std::env::var("AURORA_DLSS_FG").ok()?;
            let v = v.trim();
            (!v.is_empty()).then_some(!matches!(v, "0" | "off"))
        })
    }

    /// `AURORA_DLSS_REFLEX` for a test: `0`/`off`, `1`/`on` or `2`/`boost`
    /// whatever the setting ([`crate::DlssReflex::parse`]); unset, empty or
    /// anything else, None.
    fn reflex_forced() -> Option<crate::DlssReflex> {
        static MODE: std::sync::OnceLock<Option<crate::DlssReflex>> = std::sync::OnceLock::new();
        *MODE.get_or_init(|| crate::DlssReflex::parse(&std::env::var("AURORA_DLSS_REFLEX").ok()?))
    }

    /// The Reflex mode chosen (`RenderSettings::dlss_reflex`), unless
    /// `AURORA_DLSS_REFLEX` says otherwise; before frame generation's own
    /// need ([`crate::DlssReflex::with_fg`]).
    pub(crate) fn reflex_wanted(setting: crate::DlssReflex) -> crate::DlssReflex {
        reflex_forced().unwrap_or(setting)
    }

    /// The Reflex mode the renderer asks for (an `sl::ReflexMode`,
    /// [`set_reflex`]), given to Streamline at the next frame's start that
    /// runs Reflex's sleep ([`apply_reflex`]).
    static REFLEX_WANTED: AtomicU32 = AtomicU32::new(0);
    /// The mode the start in effect last took (`slReflexSetOptions`);
    /// [`REFLEX_NONE`] after `slInit`. A refused mode leaves it as it was
    /// (Streamline still runs that one) and is asked again at the next
    /// frame.
    static REFLEX_APPLIED: AtomicU32 = AtomicU32::new(REFLEX_NONE);
    const REFLEX_NONE: u32 = u32::MAX;

    /// The Reflex mode for the window's next frames: the setting's, raised
    /// to On while frame generation runs (renderer.rs, each frame).
    pub(crate) fn set_reflex(mode: crate::DlssReflex) {
        REFLEX_WANTED.store(mode.sl_mode(), Ordering::Relaxed);
    }

    /// The mode the renderer asks for, given to Streamline when the start
    /// in effect has another ([`REFLEX_APPLIED`]), at least `floor`. Under
    /// the lock, after `slInit`, with Reflex loaded (Windows: [`REFLEX_LOADED`];
    /// sl-ngx always has it, and applies it to its presenter's swapchain).
    /// Err with the call's error, the mode then given again next time.
    fn apply_reflex(lib: &sl::Lib, floor: crate::DlssReflex) -> Result<(), String> {
        set_reflex_mode(lib, REFLEX_WANTED.load(Ordering::Relaxed).max(floor.sl_mode()))
    }

    /// `slReflexSetOptions` with `mode` (an `sl::ReflexMode`), unless the
    /// start in effect has it already ([`REFLEX_APPLIED`]). Under the lock,
    /// after `slInit`, with Reflex loaded.
    fn set_reflex_mode(lib: &sl::Lib, mode: u32) -> Result<(), String> {
        if REFLEX_APPLIED.load(Ordering::Relaxed) == mode {
            return Ok(());
        }
        let options = sl::ReflexOptions::new(mode);
        // SAFETY: under the lock, after slInit (the caller's); `options`
        // lives through the call
        let r = unsafe { lib.latency().and_then(|f| sl::check((f.reflex_set_options)(&options))) };
        match r {
            Ok(()) => {
                REFLEX_APPLIED.store(mode, Ordering::Relaxed);
                log::info!("DLSS: Reflex {}", ["off", "on", "on + boost"].get(mode as usize).unwrap_or(&"?"));
                Ok(())
            }
            // (the mode Streamline last took stays recorded: it still runs
            // it, and `reflex_rest` asks it off once DLSS goes, Boost's
            // clocks included; the refused one is asked again next frame)
            Err(e) => Err(format!("slReflexSetOptions: {e}")),
        }
    }

    /// Windows: Reflex is wanted at the next `slInit` (the setting as the
    /// renderer is made, [`set_reflex_at_start`]): Streamline loads its
    /// plugin, with PCL's, then or not at all. Frame generation loads them
    /// too ([`FG_AT_START`]).
    #[cfg(windows)]
    static REFLEX_AT_START: AtomicBool = AtomicBool::new(false);

    /// Windows: the `slInit` in effect loaded Reflex and PCL.
    #[cfg(windows)]
    static REFLEX_LOADED: AtomicBool = AtomicBool::new(false);

    /// Windows: Streamline, started on this device with Reflex loaded,
    /// said it is supported there (`slIsFeatureSupported` for Reflex and
    /// PCL). Asked at each start, forgotten with the device.
    #[cfg(windows)]
    static REFLEX_SUPPORTED: AtomicBool = AtomicBool::new(false);

    /// The Reflex setting as the renderer is made: on Windows, whether
    /// Streamline loads Reflex at its start.
    pub(crate) fn set_reflex_at_start(setting: crate::DlssReflex) {
        #[cfg(windows)]
        REFLEX_AT_START.store(reflex_wanted(setting) != crate::DlssReflex::Off, Ordering::Relaxed);
        #[cfg(not(windows))]
        let _ = setting;
    }

    /// The Reflex setting `setting` asks for what only a restart gives: on
    /// Windows, Reflex on while the start in effect did not load it. Off
    /// needs none (Reflex stays loaded, asked off).
    pub(crate) fn reflex_restart(setting: crate::DlssReflex) -> bool {
        #[cfg(windows)]
        {
            INITED.load(Ordering::Relaxed) && reflex_wanted(setting) != crate::DlssReflex::Off && !REFLEX_LOADED.load(Ordering::Relaxed)
        }
        #[cfg(not(windows))]
        {
            let _ = setting;
            false
        }
    }

    /// Windows: Reflex asked off while the window's renderer has no DLSS
    /// drawing (another anti-aliasing chosen, or FSR standing in) and
    /// frame generation is not wanted, once:
    /// Streamline stays started with the mode last given, and On + Boost
    /// kept the card's clocks up with no frame of DLSS's to pace. The next
    /// frame DLSS draws gives the mode again ([`apply_reflex`]). The main
    /// thread sleeps no more meanwhile ([`win_reflex_sleep`]): no frame
    /// start names its tokens, until [`Dlss::fg_begin`] leaves them again.
    #[cfg(windows)]
    pub(crate) fn reflex_rest(device: &wgpu::Device, lost: &DeviceLost) {
        lock(&WIN_SLEEP).fns = None;
        let applied = REFLEX_APPLIED.load(Ordering::Relaxed);
        if applied == REFLEX_NONE || applied == crate::DlssReflex::Off.sl_mode() || !REFLEX_LOADED.load(Ordering::Relaxed) {
            return;
        }
        let Some(lib) = sl::loaded() else {
            return;
        };
        match with_started(lib, device, lost, false, |_| set_reflex_mode(lib, crate::DlssReflex::Off.sl_mode())) {
            // (said once: not asked again each frame)
            Some(Err(e)) => {
                log::warn!("DLSS: Reflex off without DLSS drawing: {e}");
                REFLEX_APPLIED.store(REFLEX_NONE, Ordering::Relaxed);
            }
            // (Streamline not started on this device: nothing of it to ask
            // off, and the lock not taken again each frame; its next start
            // gives the mode afresh)
            None => REFLEX_APPLIED.store(REFLEX_NONE, Ordering::Relaxed),
            Some(Ok(())) => {}
        }
    }

    /// Windows: Streamline's interposer is loaded, so every swapchain of the
    /// device is made and presented through its hooks, frame generation's
    /// included once its plugin is loaded, whatever the anti-aliasing
    /// (present.rs `choose`). Linux's sl-ngx hooks no swapchain.
    pub(crate) fn hooks_swapchains() -> bool {
        cfg!(windows) && sl::loaded().is_some()
    }

    /// Reflex can run on the device DLSS started on. Windows: Streamline
    /// loaded it and said it is supported there. Linux: the device has
    /// `VK_NV_low_latency2` for sl-ngx's presenter, the only swapchain it
    /// runs on (frame generation's).
    pub(crate) fn reflex_ready() -> bool {
        #[cfg(windows)]
        {
            REFLEX_SUPPORTED.load(Ordering::Relaxed)
        }
        #[cfg(target_os = "linux")]
        {
            presenter_device().is_some_and(|bits| bits & PRESENTER_LOW_LATENCY2 != 0)
        }
    }

    /// Streamline, started on this device, said frame generation is
    /// supported there (`slIsFeatureSupported`; an sl-ngx without it says
    /// no). Asked at each start, forgotten with the device.
    static FG_SUPPORTED: AtomicBool = AtomicBool::new(false);

    /// DLSS frame generation can draw on the device DLSS started on: what
    /// Preferences shows, and what the renderer waits for.
    pub(crate) fn fg_ready() -> bool {
        FG_SUPPORTED.load(Ordering::Relaxed)
    }

    /// Streamline's answer when it said no to frame generation on this
    /// device (an `sl::Result`; OK when it said yes or was not asked):
    /// `ERROR_REFLEX_API` for Reflex refused on Windows. Asked and forgotten
    /// with [`FG_SUPPORTED`].
    static FG_REFUSED: AtomicI32 = AtomicI32::new(sl::OK);

    /// Why frame generation cannot run on the device DLSS started on, when
    /// Streamline said why; None while it can, or before it was asked.
    pub(crate) fn fg_unavailable() -> Option<crate::DlssFgUnavailable> {
        let r = FG_REFUSED.load(Ordering::Relaxed);
        (r != sl::OK && !fg_ready()).then(|| super::unavailable_of(r, sl::result_name(r)))
    }

    /// `AURORA_DLSS_RR` for a test: `1` turns Ray Reconstruction on
    /// whatever the setting, `0` or `off` keeps it out, the device's
    /// extensions too; unset or empty, None.
    fn rr_forced() -> Option<bool> {
        static ON: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
        *ON.get_or_init(|| {
            let v = std::env::var("AURORA_DLSS_RR").ok()?;
            let v = v.trim();
            (!v.is_empty()).then_some(!matches!(v, "0" | "off"))
        })
    }

    /// The device was opened with Ray Reconstruction's extensions too.
    static RR_DEVICE: AtomicBool = AtomicBool::new(false);

    /// Linux: the device was opened with a second queue in family 0, for
    /// sl-ngx's presenter of frame generation ([`PRESENTER_QUEUE`]), with
    /// what was enabled for it (`SlngxPresenterDeviceBits`) below that bit;
    /// 0 when it opened without the queue. Set once the device is open.
    #[cfg(target_os = "linux")]
    static PRESENTER_DEVICE: AtomicU32 = AtomicU32::new(0);
    /// [`PRESENTER_DEVICE`]: the queue is there.
    #[cfg(target_os = "linux")]
    const PRESENTER_QUEUE: u32 = 1 << 31;
    /// `SLNGX_DEVICE_LOW_LATENCY2` (sl_ngx/present.h): VK_NV_low_latency2
    /// and VK_KHR_present_id, with `presentId`, so that Reflex works on the
    /// presenter's swapchain.
    #[cfg(target_os = "linux")]
    const PRESENTER_LOW_LATENCY2: u32 = 1 << 0;

    /// Linux: sl-ngx was asked to make a presenter in this process (frame
    /// generation, or Reflex alone), even one ended since, or one that
    /// failed: a failed start only keeps a device more at exit
    /// ([`presenter_ever_started`]).
    #[cfg(target_os = "linux")]
    static PRESENTER_EVER: AtomicBool = AtomicBool::new(false);

    /// Linux: whether sl-ngx's presenter was ever asked to start in this
    /// process: the device then stays to the process at the viewer's exit
    /// once a window outside had a swapchain (`outside::device_kept_at_exit`).
    #[cfg(target_os = "linux")]
    pub(crate) fn presenter_ever_started() -> bool {
        PRESENTER_EVER.load(Ordering::Relaxed)
    }

    /// Linux: what the device opened with for sl-ngx's presenter: None
    /// without its queue, else the `SlngxPresenterDeviceBits` enabled.
    #[cfg(target_os = "linux")]
    pub(crate) fn presenter_device() -> Option<u32> {
        let bits = PRESENTER_DEVICE.load(Ordering::Relaxed);
        (bits & PRESENTER_QUEUE != 0 && opened().is_some()).then_some(bits & !PRESENTER_QUEUE)
    }
    /// Streamline, started on this device, said whether Ray Reconstruction
    /// is supported there ([`RR_UNAVAILABLE`]): until then the renderer
    /// draws no guides ([`rr_ready_on`], [`rr_probe`]).
    static RR_KNOWN: AtomicBool = AtomicBool::new(false);
    /// Streamline's start on this device said Ray Reconstruction is not
    /// supported (`slIsFeatureSupported`): asked again only by the next
    /// start, and a retry cannot change it.
    static RR_UNAVAILABLE: AtomicBool = AtomicBool::new(false);
    /// Ray Reconstruction refused on this device after Streamline offered
    /// it: its feature, its evaluate or the video memory for its textures
    /// ([`rr_refused`]). Kept through Streamline's starts on the device (a
    /// start says only [`RR_UNAVAILABLE`]), until the next device, a retry
    /// or another model.
    static RR_REFUSED: AtomicBool = AtomicBool::new(false);
    /// Ray Reconstruction refused for a photo or film frame, whatever
    /// refused it (its render targets, its guides' textures or objects,
    /// Streamline's feature, its evaluate): from there every capture, of
    /// any size, draws super resolution, until one begins with enough more
    /// video memory free ([`super::SnapshotRr`]), the next device, a retry
    /// or another model; the window's Ray Reconstruction is left as it is
    /// ([`snapshot_rr_refused`]).
    static SNAPSHOT_RR: Mutex<super::SnapshotRr> = Mutex::new(super::SnapshotRr::NEW);

    fn snapshot_rr() -> std::sync::MutexGuard<'static, super::SnapshotRr> {
        SNAPSHOT_RR.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The device was opened with Ray Reconstruction's extensions: what
    /// the renderer draws its guides by (`RenderSettings::rr_guides`), set
    /// once the device is open and fixed with it.
    pub(crate) fn rr_device() -> bool {
        RR_DEVICE.load(Ordering::Relaxed) && opened().is_some()
    }

    /// Ray Reconstruction can draw: [`rr_device`], and Streamline did not
    /// refuse it, or has not been asked yet (it is asked when DLSS
    /// starts). What Preferences shows; a renderer asks [`rr_ready_on`] of
    /// its own device.
    pub(crate) fn rr_ready() -> bool {
        rr_device() && !RR_UNAVAILABLE.load(Ordering::Relaxed) && !RR_REFUSED.load(Ordering::Relaxed)
    }

    /// [`rr_device`], and Ray Reconstruction refused after Streamline
    /// offered it ([`RR_REFUSED`]): what [`retry`] may change, unlike
    /// Streamline saying it is not supported ([`RR_UNAVAILABLE`]).
    pub(crate) fn rr_refused_here() -> bool {
        rr_device() && !RR_UNAVAILABLE.load(Ordering::Relaxed) && RR_REFUSED.load(Ordering::Relaxed)
    }

    /// [`rr_ready`] for a renderer on `device`: false when `device` is not
    /// the one opened with Ray Reconstruction's extensions (a renderer still
    /// on a lost device, or on another adapter's), so that one never builds
    /// the guides for a device without them.
    /// Only once Streamline said Ray Reconstruction is supported there
    /// ([`RR_KNOWN`]): guides compiled before that answer were built again
    /// at once wherever it says no.
    pub(crate) fn rr_ready_on(device: &wgpu::Device) -> bool {
        RR_KNOWN.load(Ordering::Relaxed) && rr_ready() && opened().as_ref().is_some_and(|(_, d)| same(d, device))
    }

    /// Starts DLSS on `device` when it opened with Ray Reconstruction's
    /// extensions and whether Streamline supports it there is not known yet
    /// ([`RR_KNOWN`]): the renderer asks before it compiles the guides'
    /// pipelines (renderer.rs, `rr_wanted`), so that a device without Ray
    /// Reconstruction never compiles them. Nothing on a lost device, one
    /// where Streamline refused to start, or another device than the one
    /// opened (a start refused here is shown as [`with_started`] shows it).
    pub(crate) fn rr_probe(device: &wgpu::Device, lost: &DeviceLost) {
        if RR_KNOWN.load(Ordering::Relaxed)
            || !RR_DEVICE.load(Ordering::Relaxed)
            || lost.get()
            || super::refused(REFUSED.load(Ordering::Relaxed), OPENS.load(Ordering::Relaxed))
            || !opened().as_ref().is_some_and(|(_, d)| same(d, device))
        {
            return;
        }
        if let Some(lib) = sl::loaded() {
            let _ = with_started(lib, device, lost, true, |_| ());
        }
    }

    /// Ray Reconstruction was refused for a photo or film frame on the
    /// device open now and is not tried again yet: the captures' pipelines,
    /// targets and DLSS take super resolution ([`SNAPSHOT_RR`]).
    pub(crate) fn snapshot_rr_refused() -> bool {
        snapshot_rr().held
    }

    /// [`rr_device`], and Ray Reconstruction refused for a capture no
    /// smaller than the largest drawn with it since: what Preferences says
    /// and offers to [`retry`], as for the window's refusal
    /// ([`rr_refused_here`]).
    pub(crate) fn snapshot_rr_refused_here() -> bool {
        rr_device() && snapshot_rr().refused.is_some()
    }

    /// That refusal ends by itself with more video memory free; otherwise
    /// only a [`retry`] or another model ends it.
    pub(crate) fn snapshot_rr_waits() -> bool {
        snapshot_rr().waits()
    }

    /// A photo, a film frame or a 360° capture begins, before its pipelines
    /// and targets are chosen: whether a Ray Reconstruction refused before
    /// is tried again for it, which holds for all its parts. `room`: the
    /// video memory free, in bytes, and when it was read (none without a
    /// reading); `pixels`: its largest part's; `follows`: it came right after another, whose
    /// super resolution it keeps ([`super::SnapshotRr::begins`]).
    pub(crate) fn snapshot_begins(room: Option<(i64, std::time::Instant)>, pixels: u64, follows: bool) {
        let read = room.map_or_else(std::time::Instant::now, |(_, read)| read);
        let change = snapshot_rr().begins(room.map(|(room, _)| room), pixels, follows, read);
        let mb = |bytes: i64| bytes >> 20;
        match change {
            Some(super::SnapshotRrChange::Tried { room, need }) => log::info!(
                "DLSS: Ray Reconstruction for a snapshot of {pixels} pixels a part: tried again, {} MB of video memory free \
                 ({} MB awaited)",
                mb(room),
                mb(need)
            ),
            Some(super::SnapshotRrChange::Held { room, need }) => log::info!(
                "DLSS: Ray Reconstruction for a snapshot of {pixels} pixels a part: not tried, {} MB of video memory free, {} MB \
                 awaited: super resolution draws it",
                mb(room),
                mb(need)
            ),
            None => {}
        }
    }

    /// Another photo or film is drawn now, under the decision of the last
    /// [`snapshot_begins`]: what it is refused is counted by its own size
    /// and the video memory free as it began.
    pub(crate) fn snapshot_draws(drawing: super::Drawing) {
        snapshot_rr().draws(drawing);
    }

    /// The capture that began is over.
    pub(crate) fn snapshot_ends() {
        snapshot_rr().ends();
    }

    /// The video memory refused the render targets only Ray
    /// Reconstruction reads (renderer.rs, `make_targets`): refused as
    /// Streamline refusing it would be ([`rr_refused`]), so the targets are
    /// made again without them and super resolution draws.
    pub(crate) fn rr_targets_refused(report: bool) {
        rr_refused("the video memory refused its render targets", report);
    }

    /// The same for a photo or film frame's targets: remembered for the
    /// captures alone ([`SNAPSHOT_RR`]), the window's Ray
    /// Reconstruction left as it was.
    pub(crate) fn snapshot_rr_targets_refused() {
        snapshot_refusal("the video memory refused its render targets");
    }

    /// Ray Reconstruction draws with DLSS: the setting
    /// (`RenderSettings::dlss_rr`), unless `AURORA_DLSS_RR` says otherwise.
    pub(crate) fn rr_wanted(setting: bool) -> bool {
        rr_forced().unwrap_or(setting)
    }

    /// What Preferences shows: the device opened with the DLSS extensions, or
    /// why not.
    pub(crate) fn support() -> crate::DlssSupport {
        support_of(opened().is_some())
    }

    /// [`support`] for `device`, the one just opened: Ready only when it is
    /// the device opened with the DLSS extensions, not merely when one was
    /// (a VR headset's device opened as before has none).
    pub(crate) fn support_on(device: &wgpu::Device) -> crate::DlssSupport {
        support_of(opened().as_ref().is_some_and(|(_, d)| same(d, device)))
    }

    fn support_of(ours: bool) -> crate::DlssSupport {
        use crate::DlssSupport as S;
        // (VR's reason only with the files there: without, setting them up
        // is what Preferences says)
        let files = || folder().is_some_and(|dir| std::path::Path::new(dir).join(sl::SHIM).is_file());
        // (Windows: a start left on a lost device keeps DLSS off until the
        // viewer restarts, `fresh`, though the next device opens with the
        // extensions: Busy's note says so, where Ready showed FSR's rows
        // with no word why)
        #[cfg(windows)]
        let busy = BUSY.load(Ordering::Relaxed) || GIVEN_UP.load(Ordering::Relaxed);
        #[cfg(not(windows))]
        let busy = BUSY.load(Ordering::Relaxed);
        // (BUSY first: a VR headset's device opened without Streamline for that
        // reason is not the headset's doing)
        if busy && forced() != Some(false) && files() {
            S::Busy
        } else if XR.load(Ordering::Relaxed) && forced() != Some(false) && files() {
            S::Vr
        } else if ours {
            if FAILED.load(Ordering::Relaxed) { S::Failed } else { S::Ready }
        } else if forced() == Some(false) {
            S::Off
        } else if files() {
            S::NoDevice
        } else {
            S::NoFiles
        }
    }

    /// The folder the viewer looks in for the user's two files.
    /// `AURORA_DLSS_DIR`, else [`default_folder`].
    pub(crate) fn folder_named() -> Option<String> {
        std::env::var("AURORA_DLSS_DIR")
            .ok()
            .filter(|d| !d.is_empty())
            .or_else(default_folder)
    }

    /// The folder the viewer creates for them when `AURORA_DLSS_DIR` names
    /// none: `$XDG_DATA_HOME/aurora-dlss` (Linux) or
    /// `%LOCALAPPDATA%\aurora-dlss` (Windows).
    pub(crate) fn default_folder() -> Option<String> {
        #[cfg(target_os = "linux")]
        let data = std::env::var("XDG_DATA_HOME")
            .ok()
            .filter(|d| !d.is_empty())
            .or_else(|| Some(format!("{}/.local/share", std::env::var("HOME").ok()?)))?;
        #[cfg(windows)]
        let data = std::env::var("LOCALAPPDATA").ok().filter(|d| !d.is_empty())?;
        Some(std::path::Path::new(&data).join("aurora-dlss").to_string_lossy().into_owned())
    }

    /// The jitter's sign given to DLSS: where the image moved, as FSR takes
    /// it (the opposite drew a light rim on every silhouette).
    /// `AURORA_DLSS_JITTER=x|y|xy` flips the axes named, to debug it (a
    /// still scene must resolve sharp).
    fn sign() -> [f32; 2] {
        static SIGN: std::sync::OnceLock<[f32; 2]> = std::sync::OnceLock::new();
        *SIGN.get_or_init(|| {
            let flip = std::env::var("AURORA_DLSS_JITTER").unwrap_or_default();
            [
                if flip.contains('x') { -1.0 } else { 1.0 },
                if flip.contains('y') { -1.0 } else { 1.0 },
            ]
        })
    }

    /// The folder with the DLSS library the user downloaded, when the file
    /// is there.
    /// Linux: sl-ngx brought up to this viewer's commit at start
    /// ([`super::SL_NGX_COMMIT`]): when the DLSS folder has no
    /// `libsl_ngx.<commit>.so`, the setup script beside the viewer runs
    /// with `--update`, off the main thread. It asks nothing, and installs
    /// nothing when NVIDIA's licence changed since the install; the
    /// library it builds is loaded from the next start, the one there
    /// until then. Its output is `update.log` in the folder.
    #[cfg(target_os = "linux")]
    pub(crate) mod update {
        use std::sync::Mutex;

        /// What the update did, for Preferences.
        #[derive(Clone, Debug, PartialEq)]
        pub(crate) enum State {
            /// not looked at (no DLSS folder)
            Unknown,
            /// the folder has this viewer's sl-ngx
            Current,
            Running,
            /// built: loaded from the next start (the script's last line)
            Done(String),
            /// NVIDIA's licence changed: the user runs the script
            Licence,
            /// the script's last line, or why it did not run
            Failed(String),
        }

        static STATE: Mutex<State> = Mutex::new(State::Unknown);

        pub(crate) fn state() -> State {
            STATE.lock().map(|s| s.clone()).unwrap_or(State::Unknown)
        }

        fn set(state: State) {
            if let Ok(mut s) = STATE.lock() {
                *s = state;
            }
        }

        /// The setup script: beside the viewer, as a release ships it or
        /// as a package names it, or in the source checkout of a build.
        fn script() -> Option<std::path::PathBuf> {
            let exe = std::env::current_exe().ok()?;
            let here = exe.parent()?;
            [
                here.join(crate::DLSS_SETUP),
                here.join("aurora-viewer-dlss-setup"),
                here.join("../../scripts").join(crate::DLSS_SETUP),
            ]
            .into_iter()
            .find(|p| p.is_file())
        }

        pub(super) fn begin(dir: &str) {
            let dir = std::path::PathBuf::from(dir);
            if dir.join(super::super::versioned_shim()).is_file() {
                set(State::Current);
                return;
            }
            let Some(script) = script() else {
                log::warn!(
                    "DLSS: {} has no sl-ngx {} and {} is not beside the viewer: run it with --update",
                    dir.display(),
                    &super::super::SL_NGX_COMMIT[..12],
                    crate::DLSS_SETUP
                );
                set(State::Failed(format!("{} not found beside the viewer", crate::DLSS_SETUP)));
                return;
            };
            set(State::Running);
            let spawned = std::thread::Builder::new().name("dlss-update".into()).spawn(move || {
                log::info!(
                    "DLSS: building sl-ngx {} for this viewer ({} --update; its output: {})",
                    &super::super::SL_NGX_COMMIT[..12],
                    script.display(),
                    dir.join("update.log").display()
                );
                // (the script writes update.log itself, once it holds the
                // folder's lock: a second viewer's run, which finds it held,
                // exits 4 without touching the log of the run under way)
                let log_path = dir.join("update.log");
                let started = std::time::SystemTime::now();
                let mut command = std::process::Command::new("bash");
                command
                    .arg(&script)
                    .arg("--update")
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null());
                let run = aurora_child::status(&mut command);
                // its last line, when this run wrote it
                let last = std::fs::metadata(&log_path)
                    .and_then(|m| m.modified())
                    .ok()
                    .filter(|modified| *modified >= started)
                    .and_then(|_| std::fs::read_to_string(&log_path).ok())
                    .and_then(|text| text.lines().rev().find(|l| !l.trim().is_empty()).map(str::to_owned));
                let state = match run {
                    Ok(status) if status.success() => State::Done(last.unwrap_or_default()),
                    Ok(status) if status.code() == Some(3) => State::Licence,
                    // another viewer's update holds the folder: it builds
                    // the same sl-ngx, loaded from the next start
                    Ok(status) if status.code() == Some(4) => {
                        log::info!("DLSS: another viewer is updating sl-ngx in {}", dir.display());
                        set(State::Running);
                        return;
                    }
                    Ok(status) => State::Failed(last.unwrap_or_else(|| format!("{} --update: {status}", crate::DLSS_SETUP))),
                    Err(e) => State::Failed(format!("bash {}: {e}", script.display())),
                };
                match &state {
                    State::Done(line) => log::info!("DLSS: {line}"),
                    State::Licence => {
                        log::warn!(
                            "DLSS: NVIDIA's licence changed since the install: sl-ngx not updated; run {} to read it",
                            crate::DLSS_SETUP
                        )
                    }
                    other => log::error!("DLSS: sl-ngx was not updated: {other:?}"),
                }
                set(state);
            });
            if let Err(e) = spawned {
                set(State::Failed(format!("no thread: {e}")));
            }
        }
    }

    fn folder() -> Option<&'static str> {
        static DIR: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
        DIR.get_or_init(|| {
            let dir = folder_named()?;
            // Linux: the name carries a version after the prefix
            #[cfg(target_os = "linux")]
            let found = std::fs::read_dir(&dir).ok().and_then(|entries| {
                entries
                    .flatten()
                    .map(|e| e.path())
                    .find(|p| p.is_file() && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(SNIPPET)))
            });
            // Windows: the one name, in any case (the file system ignores it)
            #[cfg(windows)]
            let found = Some(std::path::Path::new(&dir).join(SNIPPET)).filter(|p| p.is_file());
            match found {
                Some(file) => {
                    log::info!("DLSS: the user's library is {}", file.display());
                    #[cfg(target_os = "linux")]
                    update::begin(&dir);
                    Some(dir)
                }
                None => {
                    // the usual case: DLSS was never set up (docs/DLSS.md)
                    log::info!(
                        "DLSS: no {SNIPPET}* in {dir} (Install NVIDIA DLSS in Preferences, or {}, puts it there): not offered",
                        sl::SETUP
                    );
                    None
                }
            }
        })
        .as_deref()
    }

    /// `slInit` was called and `slShutdown` not since; read and changed
    /// under the lock ([`STARTED`]).
    static INITED: AtomicBool = AtomicBool::new(false);

    /// The last start was left on a lost device ([`abandon`]) and the
    /// library still holds it (sl-ngx lets it go at the next device it is
    /// told of): until then nothing may shut the library down, which would
    /// call Streamline on that device. Under the lock.
    #[cfg(target_os = "linux")]
    static ABANDONED: AtomicBool = AtomicBool::new(false);

    /// Windows: a start was left on a lost device ([`abandon`]), which
    /// Streamline keeps until `slShutdown`, and a shutdown would call into
    /// it: DLSS stays off until the viewer restarts ([`fresh`]).
    #[cfg(windows)]
    static GIVEN_UP: AtomicBool = AtomicBool::new(false);

    /// Windows: the device made through the interposer while `slInit` was
    /// in effect, which Streamline attached to whether DLSS starts on it or
    /// not (DLSS off, a refused start, an adapter without the DLSS
    /// extensions). Held so that the shutdown comes while it lives
    /// ([`detach`]), not at the next instance ([`fresh`]), by when its
    /// renderer may have destroyed it. Let go under the lock ([`STARTED`]).
    #[cfg(windows)]
    static ATTACHED: Mutex<Option<wgpu::Device>> = Mutex::new(None);

    /// Windows: `device` was made through the interposer; Streamline holds
    /// it until `slShutdown` if `slInit` is in effect ([`ATTACHED`]).
    #[cfg(windows)]
    fn held_attached(device: &wgpu::Device) {
        if INITED.load(Ordering::Relaxed) {
            *ATTACHED.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(device.clone());
        }
    }

    /// Windows: the device Streamline attached to ([`ATTACHED`]) is let go,
    /// only `only`'s when given. With nothing started on it, the library is
    /// shut down first, while the device still lives (a start is ended by
    /// [`end`], which holds its own device). Not after a start left on a lost
    /// device ([`GIVEN_UP`]), which a shutdown would call into. Under the
    /// lock (`held`).
    #[cfg(windows)]
    fn detach(held: &Option<Started>, only: Option<&wgpu::Device>) {
        let mut attached = ATTACHED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(device) = attached.as_ref() else {
            return;
        };
        if only.is_some_and(|d| !same(d, device)) {
            return;
        }
        if held.is_none()
            && !GIVEN_UP.load(Ordering::Relaxed)
            && let Some(lib) = sl::loaded()
        {
            shut_down(lib);
        }
        // (the device goes after the shutdown, when this held it last)
        *attached = None;
    }

    /// The viewport of the next feature: each feature its own, never
    /// reused in the process (a retired one is freed later, beside the
    /// next).
    static VIEWPORTS: AtomicU32 = AtomicU32::new(1);

    /// `slInit`, unless it is in effect already. Under the lock.
    fn ensure_init(lib: &sl::Lib) -> Result<(), String> {
        if INITED.load(Ordering::Relaxed) {
            return Ok(());
        }
        // the viewer's own number, from its Git tag (AGENTS.md §13: never
        // the crate's)
        let version = CString::new(aurora_version::version()).unwrap_or_default();
        let dir = sl::wide(&lib.dir.to_string_lossy());
        let dirs = [dir.as_ptr()];
        let data = sl::wide(&std::env::temp_dir().to_string_lossy());
        // Ray Reconstruction's plugin too: Streamline loads what it finds
        // (on Windows `sl.dlss_d.dll`, which the user may not have copied),
        // and says per feature whether it runs ([`start`])
        // Windows: Reflex's and PCL's when Reflex is wanted at the start
        // ([`REFLEX_AT_START`]), and frame generation's, which needs them,
        // only when it is wanted then ([`FG_AT_START`])
        let all = [
            sl::FEATURE_DLSS,
            sl::FEATURE_DLSS_RR,
            sl::FEATURE_REFLEX,
            sl::FEATURE_PCL,
            sl::FEATURE_DLSS_G,
        ];
        #[cfg(windows)]
        let (fg, reflex) = {
            let fg = FG_AT_START.load(Ordering::Relaxed);
            let reflex = fg || REFLEX_AT_START.load(Ordering::Relaxed);
            FG_LOADED.store(fg, Ordering::Relaxed);
            FG_EVER_LOADED.fetch_or(fg, Ordering::Relaxed);
            REFLEX_LOADED.store(reflex, Ordering::Relaxed);
            (fg, reflex)
        };
        #[cfg(not(windows))]
        let (fg, reflex) = (false, false);
        let features = &all[..super::features_loaded(fg, reflex)];
        let mut p = sl::Preferences::new();
        p.paths_to_plugins = dirs.as_ptr();
        p.num_paths_to_plugins = 1;
        p.path_to_logs_and_data = data.as_ptr();
        p.log_message_callback = Some(sl::log_message);
        // no over-the-air updates, and Streamline's command list state
        // tracking off (the viewer restores nothing it would track)
        p.flags = sl::DISABLE_CL_STATE_TRACKING | sl::DISABLE_DEBUG_TEXT | sl::USE_FRAME_BASED_RESOURCE_TAGGING;
        // Linux: the viewer makes the instance and device itself and
        // tells the library which (`slSetVulkanInfo`)
        #[cfg(target_os = "linux")]
        {
            p.flags |= sl::USE_MANUAL_HOOKING;
        }
        p.features_to_load = features.as_ptr();
        p.num_features_to_load = features.len() as u32;
        p.engine_version = version.as_ptr();
        p.project_id = PROJECT_ID.as_ptr();
        // SAFETY: as sl.h declares it; every pointer in `p` lives through
        // the call, and the library copies what it keeps
        sl::check(unsafe { (lib.init)(&p, sl::SDK_VERSION) }).map_err(|e| format!("slInit: {e}"))?;
        INITED.store(true, Ordering::Relaxed);
        REFLEX_APPLIED.store(REFLEX_NONE, Ordering::Relaxed);
        Ok(())
    }

    /// `slShutdown`, when `slInit` is in effect: the next call that needs
    /// the library initialises it again ([`ensure_init`]). Under the lock.
    fn shut_down(lib: &sl::Lib) {
        // Windows: not under a sleep of the main thread's
        #[cfg(windows)]
        if INITED.load(Ordering::Relaxed) && !win_sleep_stop() {
            log::error!("DLSS: Reflex's sleep has not returned after {END_WAIT:?}: Streamline is left started");
            return;
        }
        if INITED.swap(false, Ordering::Relaxed) {
            // SAFETY: as sl.h declares it, under the lock
            if let Err(e) = sl::check(unsafe { (lib.shutdown)() }) {
                log::warn!("DLSS: slShutdown: {e}");
            }
        }
    }

    /// `name` for the life of the process, as wgpu-hal keeps the extension
    /// names it is given: each name kept once.
    fn interned(name: CString) -> &'static CStr {
        static NAMES: Mutex<Vec<&'static CStr>> = Mutex::new(Vec::new());
        let mut names = NAMES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(kept) = names.iter().find(|n| **n == name.as_c_str()) {
            return kept;
        }
        let kept: &'static CStr = Box::leak(name.into_boxed_c_str());
        names.push(kept);
        kept
    }

    /// The Vulkan extensions the library asks for `feature`: the
    /// instance's, then the device's (those once `slSetVulkanInfo` named
    /// an instance and physical device). Under the lock, after
    /// [`ensure_init`].
    fn requirements(lib: &sl::Lib, feature: u32) -> Result<(Vec<&'static CStr>, Vec<&'static CStr>), String> {
        let mut req = sl::FeatureRequirements::new();
        // SAFETY: as sl.h declares it; `req` lives through the call
        sl::check(unsafe { (lib.feature_requirements)(feature, &mut req) }).map_err(|e| format!("slGetFeatureRequirements: {e}"))?;
        // SAFETY: the lists the call above filled, read before any other
        // call
        let (instance, device) = unsafe {
            (
                sl::FeatureRequirements::names(req.vk_instance_extensions, req.vk_num_instance_extensions),
                sl::FeatureRequirements::names(req.vk_device_extensions, req.vk_num_device_extensions),
            )
        };
        Ok((
            instance.into_iter().map(interned).collect(),
            device.into_iter().map(interned).collect(),
        ))
    }

    /// The library's instance extensions for DLSS, each checked to be one
    /// the Vulkan loader of `entry` has. Under the lock (`held`, whose
    /// state says whether a start is running).
    fn instance_extensions(lib: &sl::Lib, held: &Option<Started>, entry: &ash::Entry) -> Result<Vec<&'static CStr>, String> {
        // With nothing started, the library is initialised afresh: the
        // instance and physical device it was last told of may be gone.
        // Not after a start left on a lost device, which a shutdown would
        // call Streamline on ([`ABANDONED`]).
        #[cfg(target_os = "linux")]
        if held.is_none() && !ABANDONED.load(Ordering::Relaxed) {
            shut_down(lib);
        }
        // Windows: only for an instance made through the interposer, the
        // library made afresh by its caller ([`fresh`])
        #[cfg(windows)]
        {
            let _ = held;
            if entry.static_fn().get_instance_proc_addr as usize != lib.get_instance_proc_addr as usize {
                return Err(String::from("the instance is not made through sl.interposer.dll"));
            }
        }
        ensure_init(lib)?;
        let (wanted, _) = requirements(lib, sl::FEATURE_DLSS)?;
        // SAFETY: a query of the loader, no layer named
        let have = unsafe { entry.enumerate_instance_extension_properties(None) }.map_err(|e| e.to_string())?;
        for name in &wanted {
            if !have.iter().any(|e| e.extension_name_as_c_str() == Ok(*name)) {
                return Err(format!("no instance extension {name:?}"));
            }
        }
        Ok(wanted)
    }

    /// The library's device extensions for DLSS on `adapter`, each checked
    /// to be one its device supports. Under the lock.
    fn device_extensions(lib: &sl::Lib, adapter: &wgpu::hal::vulkan::Adapter) -> Result<Vec<&'static CStr>, String> {
        ensure_init(lib)?;
        // Linux: the adapter named first, without a device, so that the
        // library asks Streamline about this one (on Windows the interposer sees
        // the instance and device being made)
        #[cfg(target_os = "linux")]
        {
            let info = sl::VulkanInfo::new(
                adapter.shared_instance().raw_instance().handle(),
                adapter.raw_physical_device(),
                vk::Device::null(),
            );
            // SAFETY: as sl_helpers_vk.h declares it, with the adapter's
            // live instance and physical device
            sl::check(unsafe { (lib.set_vulkan_info)(&info) }).map_err(|e| format!("slSetVulkanInfo: {e}"))?;
        }
        let (_, wanted) = requirements(lib, sl::FEATURE_DLSS)?;
        for name in &wanted {
            if !adapter.physical_device_capabilities().supports_extension(name) {
                return Err(format!("no device extension {name:?}"));
            }
        }
        Ok(wanted)
    }

    /// Ray Reconstruction's instance extensions beyond `wanted` (super
    /// resolution's), when the library names them and the Vulkan loader of
    /// `entry` has them all; None, with the reason in the log, and the
    /// instance is made for super resolution alone. After
    /// [`instance_extensions`], under the lock.
    fn rr_instance_extensions(lib: &sl::Lib, entry: &ash::Entry, wanted: &[&'static CStr]) -> Option<Vec<&'static CStr>> {
        let (all, _) = requirements(lib, sl::FEATURE_DLSS_RR)
            .map_err(|e| log::info!("DLSS: no Ray Reconstruction on this instance ({e})"))
            .ok()?;
        let extra: Vec<_> = all.into_iter().filter(|n| !wanted.contains(n)).collect();
        if extra.is_empty() {
            return Some(extra);
        }
        // SAFETY: a query of the loader, no layer named
        let have = match unsafe { entry.enumerate_instance_extension_properties(None) } {
            Ok(have) => have,
            Err(e) => {
                log::info!("DLSS: no Ray Reconstruction on this instance (the loader's extensions: {e})");
                return None;
            }
        };
        let missing: Vec<_> = extra
            .iter()
            .filter(|n| !have.iter().any(|e| e.extension_name_as_c_str() == Ok(**n)))
            .collect();
        if !missing.is_empty() {
            log::info!("DLSS: no Ray Reconstruction on this instance (missing {missing:?})");
            return None;
        }
        log::info!("DLSS: Ray Reconstruction's instance extensions beyond super resolution's: {extra:?}");
        Some(extra)
    }

    /// Ray Reconstruction's device extensions beyond `wanted` (super
    /// resolution's) on `adapter`, when the library names them and the
    /// device supports them all; None, with the reason in the log, and the
    /// device opens for super resolution alone. After
    /// [`device_extensions`] (which named the adapter), under the lock.
    fn rr_device_extensions(lib: &sl::Lib, adapter: &wgpu::hal::vulkan::Adapter, wanted: &[&'static CStr]) -> Option<Vec<&'static CStr>> {
        let (_, all) = requirements(lib, sl::FEATURE_DLSS_RR)
            .map_err(|e| log::info!("DLSS: no Ray Reconstruction on this device ({e})"))
            .ok()?;
        let extra: Vec<_> = all.into_iter().filter(|n| !wanted.contains(n)).collect();
        let caps = adapter.physical_device_capabilities();
        let missing: Vec<_> = extra.iter().filter(|n| !caps.supports_extension(n)).collect();
        if !missing.is_empty() {
            log::info!("DLSS: no Ray Reconstruction on this device (missing {missing:?})");
            return None;
        }
        log::info!("DLSS: Ray Reconstruction's device extensions beyond super resolution's: {extra:?}");
        Some(extra)
    }

    /// Linux: what the device opens with for sl-ngx's presenter of frame
    /// generation (sl_ngx/present.h), beyond `wanted`: a second queue in
    /// family 0, the one wgpu takes its queue from, and with it, where
    /// the library names them and the device has them with `presentId`,
    /// VK_KHR_present_id and VK_NV_low_latency2 (Reflex on the presenter's
    /// swapchain): those extensions and whether they are there. None,
    /// with the reason in the log, without the second queue: frame
    /// generation then presents the prototype's way (dlss_fg.rs). The
    /// library's other presenter extensions (present_id2, present_wait2,
    /// present_timing) want feature structures this ash does not have:
    /// the presenter runs without them, its shown counts unmeasured.
    /// Nor is VK_KHR_swapchain_maintenance1 asked for: it needs the
    /// instance's surface_maintenance1, which wgpu does not enable, so
    /// the presenter lets an old swapchain go once its queue is idle.
    /// After [`device_extensions`] (which named the adapter), under the
    /// lock.
    #[cfg(target_os = "linux")]
    fn presenter_device_extensions(
        lib: &sl::Lib,
        adapter: &wgpu::hal::vulkan::Adapter,
        wanted: &[&'static CStr],
    ) -> Option<(Vec<&'static CStr>, bool)> {
        let instance = adapter.shared_instance().raw_instance();
        let physical = adapter.raw_physical_device();
        // SAFETY: a query of the adapter's live physical device
        let families = unsafe { instance.get_physical_device_queue_family_properties(physical) };
        let count = families.first().map_or(0, |f| f.queue_count);
        if count < 2 {
            log::info!(
                "DLSS: frame generation presents the prototype's way: queue family 0 has {count} queue(s), the presenter wants a second"
            );
            return None;
        }
        let names = [vk::KHR_PRESENT_ID_NAME, vk::NV_LOW_LATENCY2_NAME];
        let listed = requirements(lib, sl::FEATURE_DLSS_G).map(|(_, device)| device).unwrap_or_default();
        let caps = adapter.physical_device_capabilities();
        let mut present_id = vk::PhysicalDevicePresentIdFeaturesKHR::default();
        let mut features = vk::PhysicalDeviceFeatures2::default().push_next(&mut present_id);
        // SAFETY: as above; `features` and its chain live through the call
        unsafe { instance.get_physical_device_features2(physical, &mut features) };
        let low_latency = present_id.present_id == vk::TRUE && names.iter().all(|n| listed.contains(n) && caps.supports_extension(n));
        if !low_latency {
            log::info!("DLSS: frame generation's presenter without Reflex: no VK_NV_low_latency2 with VK_KHR_present_id here");
        }
        let extra = if low_latency {
            names.into_iter().filter(|n| !wanted.contains(n)).collect()
        } else {
            Vec::new()
        };
        Some((extra, low_latency))
    }

    /// The library's instance extensions, for the instance OpenXR makes
    /// for a VR headset (xr_device.rs): None when DLSS is not set up or
    /// the query failed (the log says why), and the instance is made as
    /// before.
    pub(crate) fn xr_instance_extensions(entry: &ash::Entry) -> Option<Vec<&'static CStr>> {
        if forced() == Some(false) {
            return None;
        }
        let held = idle(&XR_PROBE_BUSY)?;
        let dir = folder()?;
        let lib = sl::lib(dir)?;
        instance_extensions(lib, &held, entry)
            .map_err(|e| log::error!("DLSS: {e}, for the VR headset's instance: FSR draws"))
            .ok()
    }

    /// Streamline's lock, when Streamline may be called for a new instance's
    /// extensions: held by the caller across the query, so that no other
    /// thread enters Streamline beside it. None when a thread holds it longer
    /// than [`END_WAIT`] (one inside a Streamline call on a device lost
    /// meanwhile, [`let_go`]), or when Streamline is started on a live device for
    /// a render thread left behind ([`kept_for_left_behind`]): Streamline is not
    /// called beside either, and the instance is made without it (FSR
    /// draws on its devices). `probe` keeps the answer for the devices of
    /// that instance ([`PROBE_BUSY`], [`XR_PROBE_BUSY`]).
    fn idle(probe: &AtomicBool) -> Option<std::sync::MutexGuard<'static, Option<Started>>> {
        static SAID: AtomicBool = AtomicBool::new(false);
        let Some(held) = super::lock_within(&STARTED, END_WAIT) else {
            probe.store(true, Ordering::Relaxed);
            log::error!(
                "DLSS: Streamline still busy after {END_WAIT:?} (a call that has not returned): the instance is made without it, FSR draws"
            );
            return None;
        };
        let kept = kept_for_left_behind(&held);
        probe.store(kept, Ordering::Relaxed);
        if kept {
            // (once: every instance made while that thread is out says the same)
            if !SAID.swap(true, Ordering::Relaxed) {
                log::error!("DLSS: Streamline kept for a render thread left behind: instances are made without it, FSR draws");
            }
            return None;
        }
        Some(held)
    }

    /// Streamline as `held` is kept for a render thread left behind
    /// ([`LEFT_BEHIND`]): started on a device that still works, where that
    /// thread may still evaluate its features. Nothing started, or a start
    /// on a lost device (whose calls `with_started` refuses, that thread's
    /// too), keeps nothing from the next device.
    fn kept_for_left_behind(held: &Option<Started>) -> bool {
        LEFT_BEHIND.load(Ordering::Relaxed) && held.as_ref().is_some_and(|st| !st.lost.get())
    }

    /// The library's device extensions, for the device OpenXR opens for a
    /// VR headset (xr_device.rs), whose instance has its extensions: None
    /// when the lock is busy or the query failed (the log says why), and
    /// the device is opened as before.
    pub(crate) fn xr_device_extensions(adapter: &wgpu::hal::vulkan::Adapter) -> Option<Vec<&'static CStr>> {
        let dir = folder()?;
        let lib = sl::lib(dir)?;
        let Some(_held) = super::lock_within(&STARTED, END_WAIT) else {
            log::error!("DLSS: Streamline still busy after {END_WAIT:?}, for the VR headset's device: FSR draws");
            return None;
        };
        device_extensions(lib, adapter)
            .map_err(|e| log::error!("DLSS: {e}, for the VR headset's device: FSR draws"))
            .ok()
    }

    /// A device is being opened: the one opened for DLSS before is
    /// forgotten until the new one is known ([`request_device`],
    /// [`opened_for_xr`]), and a start Streamline refused, or a failure shown,
    /// is the new device's to find again. Streamline started on the previous
    /// device is let go ([`let_go`]): its renderer is gone (gpu_recovery.rs
    /// drops it first), and a device left while it works, VR's after the
    /// runtime closed, is not kept open by Streamline until DLSS starts again,
    /// which may be never. False when Streamline's lock could not be taken: the
    /// new device then opens without Streamline ([`BUSY`]), so that the recovery
    /// finishes. `xr`: the VR headset's device, from its own instance.
    pub(crate) fn opening_device(xr: bool) -> bool {
        let free = let_go(Ending::Moving);
        // (also when the start was not let go: its frame generation is the
        // previous device's)
        fg_forget();
        *opened() = None;
        XR.store(false, Ordering::Relaxed);
        // Ray Reconstruction is forgotten with it: only [`request_device`]
        // opens a device with its extensions (a VR headset's has OpenXR's
        // and super resolution's), and a refusal belongs to the device
        // Streamline gave it
        RR_DEVICE.store(false, Ordering::Relaxed);
        RR_KNOWN.store(false, Ordering::Relaxed);
        RR_UNAVAILABLE.store(false, Ordering::Relaxed);
        RR_REFUSED.store(false, Ordering::Relaxed);
        FG_SUPPORTED.store(false, Ordering::Relaxed);
        FG_REFUSED.store(sl::OK, Ordering::Relaxed);
        #[cfg(windows)]
        REFLEX_SUPPORTED.store(false, Ordering::Relaxed);
        snapshot_rr().forget();
        FAILED.store(false, Ordering::Relaxed);
        REFUSAL.store(false, Ordering::Relaxed);
        let probe = if xr { &XR_PROBE_BUSY } else { &PROBE_BUSY };
        BUSY.store(!free || probe.load(Ordering::Relaxed), Ordering::Relaxed);
        OPENS.fetch_add(1, Ordering::Relaxed);
        free
    }

    /// The render thread of a renderer that closed did not leave within
    /// its wait (render_thread.rs, `Host`'s drop) and was left behind with
    /// its backend: a start of Streamline on a device that still works is kept
    /// for it, not ended until it returns ([`closing`]), and the devices opened beside it run without
    /// DLSS ([`LEFT_BEHIND`]). Waits for nothing (called at exit too).
    pub(crate) fn left_behind() {
        if !LEFT_BEHIND.swap(true, Ordering::Relaxed) {
            log::error!(
                "DLSS: a render thread was left behind in a GPU call: Streamline, if started on a device that works, stays as it is \
                 for it, and the next devices open without DLSS while it does (FSR draws)"
            );
        }
    }

    /// The main renderer of `device` is closing for good on a device that
    /// still works (renderer.rs, `Backend`'s drop: the viewer's exit, or a
    /// switch to or from VR): Streamline is let go there now, as when the next
    /// device opens, and the device is no longer held here, so the Vulkan
    /// device is destroyed with its renderer and Streamline shut down before
    /// it; at the exit, after frame generation and a window outside, or a
    /// render thread left behind, the device is left to the process instead
    /// (`outside::device_kept_at_exit`).
    /// Bounded as [`let_go`] is: an exit never waits on Streamline for longer.
    ///
    /// Only `device`'s own: this may come late, from a render thread left
    /// behind that returned at last (its detached result, the backend, is
    /// dropped on it when it ends), after the next device opened. So the
    /// check and the clearing are done under Streamline's lock, which
    /// [`opening_device`]'s [`let_go`] and `with_started` take too, and touch
    /// only what is `device`'s: the next device's opening and start stay.
    /// A start kept for that thread ([`LEFT_BEHIND`]) is ended here, its
    /// renderer gone, and the flag with it: later devices open with Streamline.
    pub(crate) fn closing(device: &wgpu::Device) {
        let Some(mut held) = super::lock_within(&STARTED, END_WAIT) else {
            // (Streamline left to the thread in it, as `let_go` does; the device
            // is still not held here, whatever opens next)
            let mut opened = opened();
            if opened.as_ref().is_some_and(|(_, d)| same(d, device)) {
                *opened = None;
            }
            log::error!("DLSS: Streamline still busy after {END_WAIT:?} (a call that has not returned): not shut down with its device");
            return;
        };
        {
            let mut opened = opened();
            if opened.as_ref().is_some_and(|(_, d)| same(d, device)) {
                *opened = None;
            }
        }
        // Windows: with nothing started on it, the library shut down now,
        // with the device it attached to (DLSS off, refused)
        #[cfg(windows)]
        detach(&held, Some(device));
        if !held.as_ref().is_some_and(|st| same(&st.device, device)) {
            return;
        }
        let Some(old) = held.take() else {
            return;
        };
        LEFT_BEHIND.store(false, Ordering::Relaxed);
        match sl::loaded() {
            Some(lib) => drop(end(lib, old, held, Ending::Closing)),
            None => abandon(old),
        }
    }

    /// Streamline's state taken from wherever it was started and ended there
    /// ([`end`]), or left ([`abandon`]) on a lost device. Streamline's lock is
    /// taken within [`END_WAIT`] or not at all: a thread inside a Streamline
    /// call on a device lost meanwhile may never return, with the lock
    /// held, and the main thread opening the next device would wait for
    /// it for ever (`Host`'s drop leaves such a render thread behind,
    /// render_thread.rs). Then nothing of Streamline is touched (that thread
    /// owns it), and false.
    fn let_go(why: Ending) -> bool {
        let Some(mut held) = super::lock_within(&STARTED, END_WAIT) else {
            log::error!(
                "DLSS: Streamline still busy on the previous device after {END_WAIT:?} (a call that has not returned): \
                 left to it, the new device opens without DLSS and FSR draws"
            );
            return false;
        };
        // (a render thread left behind may still evaluate there: nothing
        // of it is ended; a start on a lost device is abandoned as always)
        if kept_for_left_behind(&held) {
            log::warn!("DLSS: Streamline kept as it is for a render thread left behind: the new device opens without DLSS, FSR draws");
            return false;
        }
        // Nothing is kept for a thread left behind, if one was: the device
        // open now is let go under Streamline's lock, which `with_started` reads it
        // under, so that thread cannot start Streamline on its device from here,
        // and the flag goes, so that the next device's own start is not
        // taken for that thread's (it is ended as any other). Windows: with
        // nothing started, the library is shut down first, while the device it
        // attached to still lives ([`detach`]).
        #[cfg(windows)]
        detach(&held, None);
        *opened() = None;
        LEFT_BEHIND.store(false, Ordering::Relaxed);
        let Some(old) = held.take() else {
            return true;
        };
        match sl::loaded() {
            Some(lib) => end(lib, old, held, why).is_some(),
            None => {
                abandon(old);
                true
            }
        }
    }

    /// OpenXR opened `device` for a VR headset (xr_device.rs). `with_dlss`: with
    /// the DLSS extensions on its instance and device, and then DLSS draws
    /// there as on a device of [`request_device`]; without, DLSS is not
    /// offered while the headset owns the device, and Preferences says why.
    pub(crate) fn opened_for_xr(adapter: &wgpu::Adapter, device: &wgpu::Device, with_dlss: bool) {
        // (with the interposer as the loader, `xr_entry`, Streamline
        // attached to it either way)
        #[cfg(windows)]
        held_attached(device);
        if with_dlss {
            *opened() = Some((adapter.clone(), device.clone()));
            log::info!(
                "DLSS: VR headset's device opened with the DLSS extensions on {}",
                adapter.get_info().name
            );
        } else {
            *opened() = None;
            XR.store(true, Ordering::Relaxed);
            log::info!("DLSS: VR headset's device opened without the DLSS extensions: FSR draws");
        }
    }

    /// Streamline refused to start on the device open now ([`REFUSED`]): nothing
    /// but [`retry`] or another device asks it again. A refusal met here
    /// is [`FAILED`] for Preferences, with its Try again button, Streamline not
    /// asked, whichever view meets it: a refusal is the device's, not a
    /// view's (with VR drawing, only the eyes ask, and neither reports
    /// its own failures), and DLAA asks Streamline nothing before its feature,
    /// so no other path would show it.
    pub(crate) fn refused_here() -> bool {
        let refused = super::refused(REFUSED.load(Ordering::Relaxed), OPENS.load(Ordering::Relaxed));
        if refused {
            refusal_shown();
        }
        refused
    }

    /// The user asked to try DLSS again (Preferences): a start Streamline
    /// refused is asked again, Ray Reconstruction too when it was refused,
    /// and every renderer makes its feature anew ([`retry_asked`]).
    /// [`FAILED`] stays until a feature is made.
    pub(crate) fn retry() {
        REFUSED.store(0, Ordering::Relaxed);
        // Ray Reconstruction's refusal too: a feature refused again sets it
        // back (`rr_refused`), so a retry costs at most one more pipeline
        // rebuild
        RR_REFUSED.store(false, Ordering::Relaxed);
        snapshot_rr().forget();
        #[cfg(windows)]
        super::dlss_nr::retry();
        RETRIES.fetch_add(1, Ordering::Relaxed);
        log::info!("DLSS: trying again, as asked");
    }

    /// Another Ray Reconstruction model was picked (Preferences): a
    /// refusal is forgotten, so the renderer builds the guides again and
    /// asks Streamline with that model; refused again, it is set back
    /// (`rr_refused`).
    pub(crate) fn rr_retry() {
        let snapshot = snapshot_rr().forget();
        if RR_REFUSED.swap(false, Ordering::Relaxed) || snapshot {
            log::info!("DLSS: Ray Reconstruction tried again, with another model");
        }
    }

    /// Ray Reconstruction refused for a photo or film frame
    /// ([`snapshot_rr_refused`]).
    fn snapshot_refusal(why: &str) {
        let (waits, room) = {
            let mut rr = snapshot_rr();
            if !rr.refuse(std::time::Instant::now()) {
                return;
            }
            (rr.waits(), rr.drawing.room)
        };
        let until = match room.filter(|_| waits) {
            Some(room) => format!("until enough video memory is free ({} MB now), or Try again", room >> 20),
            None => String::from("until Try again"),
        };
        log::warn!("DLSS: Ray Reconstruction for a snapshot: {why}: super resolution draws the snapshots from here, {until}");
    }

    /// A [`retry`] came since `seen`, which is moved to it.
    pub(crate) fn retry_asked(seen: &mut u64) -> bool {
        let now = RETRIES.load(Ordering::Relaxed);
        std::mem::replace(seen, now) != now
    }

    /// The instance made by [`instance`] was replaced by a plain one (the
    /// Windows adapter retry): a device from it has no DLSS extensions.
    #[cfg(windows)]
    pub(crate) fn forget_instance() {
        INSTANCE.store(false, Ordering::Relaxed);
    }

    /// Windows: `surface`, a window outside the viewer's (outside.rs), makes
    /// its swapchains past Streamline, when `instance` was made through its
    /// interposer ([`made`]): with automatic hooking the interposer hooks
    /// every swapchain the device makes, and frame generation supports one,
    /// the main window's (DLSS-G programming guide §4.0, *Handle multiple
    /// swap-chains*; ProgrammingGuide §2.16; #5344). The surface's swapchain
    /// functions (make, images, acquire, present, destroy) are loaded for the
    /// same `VkInstance` through the system's loader, `vulkan-1.dll`, which the
    /// interposer itself passes the calls on to: the interposer wraps no
    /// handle, so the device, its queue and the surface are the same, and
    /// Streamline never sees those swapchains. Its plugins stay loaded: the
    /// main window keeps frame generation and Reflex, and nothing is let go
    /// of. wgpu's waits for the device (before a swapchain is made again or
    /// destroyed) still go through the interposer, as the device's do.
    ///
    /// Ok(true): the surface makes its swapchains past Streamline; Ok(false):
    /// Streamline is not loaded, or the instance is not the interposer's
    /// (logged), nothing to keep apart.
    /// Err when it is and the swapchain cannot be kept from it (the system's
    /// loader cannot be loaded, the surface takes no other functions): frame
    /// generation would take the swapchain, so the window must not be opened
    /// outside. Before the surface is first configured.
    #[cfg(windows)]
    pub(crate) fn swapchains_past_streamline(instance: &wgpu::Instance, surface: &wgpu::Surface<'_>) -> Result<bool, String> {
        use wgpu::hal::api::Vulkan;
        let Some(lib) = sl::loaded() else {
            return Ok(false);
        };
        // SAFETY: read only, the instance lives through the call
        let Some(hal) = (unsafe { instance.as_hal::<Vulkan>() }) else {
            log::warn!("DLSS frame generation: window outside: not a Vulkan instance, its swapchain made as usual");
            return Ok(false);
        };
        let shared = hal.shared_instance();
        // (the entry `interposer_entry` gives is the interposer's own
        // vkGetInstanceProcAddr, compared by address)
        if shared.entry().static_fn().get_instance_proc_addr as usize != lib.get_instance_proc_addr as usize {
            log::info!("DLSS frame generation: window outside: the instance is not Streamline's, its swapchain made as usual");
            return Ok(false);
        }
        let Some(entry) = system_loader() else {
            return Err(String::from(
                "the system's Vulkan loader (vulkan-1.dll) could not be loaded to keep its swapchain from DLSS frame generation",
            ));
        };
        // SAFETY: the interposer made this `VkInstance` through the system's
        // loader and hands its handle on unwrapped, so that loader's
        // functions take it, and its device's handles
        let functions = unsafe { ash::Instance::load(entry.static_fn(), shared.raw_instance().handle()) };
        // SAFETY: read only, the surface lives through the call
        let Some(hal_surface) = (unsafe { surface.as_hal::<Vulkan>() }) else {
            return Err(String::from(
                "its surface is not a Vulkan one, frame generation would take its swapchain",
            ));
        };
        // SAFETY: `functions` is loaded for the instance the surface was
        // made from (`instance`'s), and the caller has not configured it yet
        if unsafe { hal_surface.set_swapchain_instance(functions) } {
            Ok(true)
        } else {
            Err(String::from(
                "its surface takes no other swapchain functions, frame generation would take its swapchain",
            ))
        }
    }

    /// Windows: the system's Vulkan loader, loaded once and kept for the
    /// process (the swapchains [`swapchains_past_streamline`] gives it
    /// call its functions until they go). The interposer loaded it already:
    /// a module of that name already in the process is the one Windows
    /// gives back.
    #[cfg(windows)]
    fn system_loader() -> Option<&'static ash::Entry> {
        static LOADER: std::sync::OnceLock<Option<ash::Entry>> = std::sync::OnceLock::new();
        LOADER
            .get_or_init(|| {
                // SAFETY: the system's loader, as wgpu-hal loads it, kept loaded
                match unsafe { ash::Entry::load() } {
                    Ok(entry) => Some(entry),
                    Err(e) => {
                        log::error!("DLSS frame generation: vulkan-1.dll: {e}");
                        None
                    }
                }
            })
            .as_ref()
    }

    /// A Vulkan instance with the DLSS extensions, when DLSS is wanted.
    pub(crate) fn instance(desc: &wgpu::InstanceDescriptor) -> Option<wgpu::Instance> {
        INSTANCE.store(false, Ordering::Relaxed);
        RR_INSTANCE.store(false, Ordering::Relaxed);
        // opened with Streamline whenever the user's files are there, so that the
        // setting turns DLSS on and off without a new device
        if forced() == Some(false) {
            return None;
        }
        let dir = folder()?;
        // Windows: the previous device's start ended first, while that
        // device lives (the library shuts down before it goes, [`fresh`])
        #[cfg(windows)]
        if !let_go(Ending::Moving) {
            return None;
        }
        // (held across the instance's making, which asks the library; no
        // wgpu resource is touched under it)
        let held = idle(&PROBE_BUSY)?;
        let lib = sl::lib(dir)?;
        // Ray Reconstruction's extensions too, when the loader has them all
        // (`rr_instance_extensions`); refused with them, super resolution's
        // alone, so DLSS is not lost for it
        let with_rr = rr_forced() != Some(false);
        let mut raw = made(lib, &held, desc, with_rr);
        if with_rr && let Err(e) = &raw {
            log::error!("DLSS: {e}: making the instance with super resolution's extensions alone");
            raw = made(lib, &held, desc, false);
        }
        drop(held);
        match raw {
            Ok((raw, rr)) => {
                INSTANCE.store(true, Ordering::Relaxed);
                RR_INSTANCE.store(rr, Ordering::Relaxed);
                // Linux's is wgpu-hal's own, with the layer when asked.
                // Windows' stays without it: once the instance has the
                // layer and debug_utils, Streamline 2.14 registers its own
                // messenger, which passes each message to its log as a
                // printf format, and the `%` of SPIR-V messages crash it
                #[cfg(windows)]
                if let Some(text) = crate::main_thread::validation_unreached(
                    desc.flags,
                    "the Vulkan instance made through Streamline for DLSS",
                    "start with AURORA_DLSS=0",
                ) {
                    log::warn!("{text}");
                }
                // SAFETY: `raw` is a live Vulkan instance made with wgpu's
                // own instance flags and extensions, handed over whole
                Some(unsafe { wgpu::Instance::from_hal::<Vulkan>(raw) })
            }
            Err(e) => {
                log::error!("DLSS: {e}: FSR draws");
                None
            }
        }
    }

    /// Linux: wgpu-hal's own instance, the library's extensions added as
    /// it is made, Ray Reconstruction's too with `with_rr` when the loader
    /// has them all (the instance says whether they were). Under the lock
    /// (`held`).
    #[cfg(target_os = "linux")]
    fn made(
        lib: &sl::Lib,
        held: &Option<Started>,
        desc: &wgpu::InstanceDescriptor,
        with_rr: bool,
    ) -> Result<(wgpu::hal::vulkan::Instance, bool), String> {
        let mut added = Err(String::from("the instance was made without asking"));
        let mut rr = false;
        // SAFETY: the descriptor is wgpu's own, copied field by field; the
        // callback only reads the entry and pushes names kept for the life
        // of the process (`interned`) onto the extensions asked for
        let raw = unsafe {
            wgpu::hal::vulkan::Instance::init_with_callback(
                &wgpu::hal::InstanceDescriptor {
                    name: "wgpu",
                    flags: desc.flags,
                    memory_budget_thresholds: desc.memory_budget_thresholds,
                    backend_options: desc.backend_options.clone(),
                    telemetry: None,
                    display: None,
                },
                Some(Box::new(|args| {
                    added = instance_extensions(lib, held, args.entry).map(|mut wanted| {
                        if with_rr && let Some(extra) = rr_instance_extensions(lib, args.entry, &wanted) {
                            wanted.extend(extra);
                            rr = true;
                        }
                        for name in wanted {
                            if !args.extensions.contains(&name) {
                                args.extensions.push(name);
                            }
                        }
                    });
                })),
            )
        }
        .map_err(|e| format!("instance with the DLSS extensions failed: {e}"))?;
        added.map(|()| (raw, rr))
    }

    /// Windows: the instance made through the interposer's
    /// `vkGetInstanceProcAddr`, so that Streamline sees it made, and the
    /// device and swapchains made from it (wgpu-hal loads every function
    /// through the instance). Made as wgpu-hal's `init_with_callback`
    /// makes it, without the validation layer and its messenger. Under the
    /// lock (`held`).
    #[cfg(windows)]
    fn made(
        lib: &sl::Lib,
        held: &Option<Started>,
        desc: &wgpu::InstanceDescriptor,
        with_rr: bool,
    ) -> Result<(wgpu::hal::vulkan::Instance, bool), String> {
        // slInit before any Vulkan call through the interposer (making
        // the entry already asks it for the global functions)
        fresh(lib, held)?;
        ensure_init(lib)?;
        let entry = interposer_entry(lib);
        let mut wanted = instance_extensions(lib, held, &entry)?;
        // Ray Reconstruction's too, when the loader has them all
        let mut rr = false;
        if with_rr && let Some(extra) = rr_instance_extensions(lib, &entry, &wanted) {
            wanted.extend(extra);
            rr = true;
        }
        // SAFETY: queries of the interposer's loader
        let version = unsafe { entry.try_enumerate_instance_version() }
            .map_err(|e| format!("vkEnumerateInstanceVersion: {e}"))?
            .unwrap_or(vk::API_VERSION_1_0);
        // (wgpu-hal's choice: 1.0 for a 1.0 loader, else the 1.3 it targets)
        let api = if version < vk::API_VERSION_1_1 {
            vk::API_VERSION_1_0
        } else {
            vk::API_VERSION_1_3
        };
        let mut extensions = wgpu::hal::vulkan::Instance::desired_extensions(&entry, version, desc.flags)
            .map_err(|e| format!("the instance's extensions: {e}"))?;
        for name in wanted {
            if !extensions.contains(&name) {
                extensions.push(name);
            }
        }
        // SAFETY: as above
        let optimus = unsafe { entry.enumerate_instance_layer_properties() }
            .is_ok_and(|layers| layers.iter().any(|l| l.layer_name_as_c_str() == Ok(c"VK_LAYER_NV_optimus")));
        let pointers: Vec<_> = extensions.iter().map(|name| name.as_ptr()).collect();
        let app = vk::ApplicationInfo::default()
            .application_name(c"wgpu")
            .application_version(1)
            .engine_name(c"wgpu-hal")
            .engine_version(2)
            .api_version(api);
        let create = vk::InstanceCreateInfo::default()
            .application_info(&app)
            .enabled_extension_names(&pointers);
        // SAFETY: the create info and its pointees live through the call;
        // every extension is the loader's (wgpu-hal's list keeps only
        // those, `instance_extensions` checked the library's)
        let raw = unsafe { entry.create_instance(&create, None) }.map_err(|e| format!("vkCreateInstance: {e}"))?;
        // SAFETY: `raw` was made from `entry` with `api`, wgpu's flags and
        // a superset of `desired_extensions`; wgpu-hal destroys it (no
        // callback), through the interposer, which only passes that on
        unsafe {
            wgpu::hal::vulkan::Instance::from_raw(
                entry,
                raw,
                version,
                0,
                None,
                extensions,
                desc.flags,
                desc.memory_budget_thresholds,
                optimus,
                None,
            )
        }
        .map(|raw| (raw, rr))
        .map_err(|e| format!("the instance through sl.interposer.dll: {e}"))
    }

    /// The interposer as the Vulkan loader. After [`ensure_init`]: making
    /// it already calls the interposer.
    #[cfg(windows)]
    fn interposer_entry(lib: &sl::Lib) -> ash::Entry {
        // SAFETY: the interposer's own `vkGetInstanceProcAddr`, kept loaded
        // for the process (`sl::lib`), with the type vulkan_core.h gives it
        unsafe {
            ash::Entry::from_static_fn(ash::StaticFn {
                get_instance_proc_addr: lib.get_instance_proc_addr,
            })
        }
    }

    /// Windows: the library afresh for a new instance. Streamline attaches
    /// to the first device made through the interposer after `slInit`, and
    /// to no other until `slShutdown`, which must come while the device it
    /// holds lives (its plugins free their objects there). So the shutdown
    /// comes when a start ends, as on Linux ([`end`]), with the device;
    /// with nothing started, when the device it attached to is let go
    /// ([`detach`]); and here only for what neither reached (the library
    /// no longer holds a device then). A start left on a lost
    /// device ([`abandon`]) cannot be shut down safely, nor let go, as
    /// sl-ngx does: DLSS stays off until the viewer restarts
    /// ([`GIVEN_UP`]). Under the lock (`held`).
    #[cfg(windows)]
    fn fresh(lib: &sl::Lib, held: &Option<Started>) -> Result<(), String> {
        if GIVEN_UP.load(Ordering::Relaxed) {
            return Err(String::from(
                "Streamline still holds the device lost before: DLSS is off until the viewer restarts",
            ));
        }
        if held.is_some() {
            return Err(String::from("DLSS still runs on the previous device"));
        }
        shut_down(lib);
        Ok(())
    }

    /// Windows: the Vulkan loader for the instance OpenXR makes for a VR
    /// headset (xr_device.rs): the interposer, the library made ready, so
    /// that Streamline sees that instance and its device made. None for
    /// the system's loader (no DLSS in VR then: the log says why).
    #[cfg(windows)]
    pub(crate) fn xr_entry() -> Option<ash::Entry> {
        if forced() == Some(false) {
            return None;
        }
        let dir = folder()?;
        if !let_go(Ending::Moving) {
            return None;
        }
        let held = idle(&XR_PROBE_BUSY)?;
        let lib = sl::lib(dir)?;
        let ready = fresh(lib, &held).and_then(|()| ensure_init(lib));
        drop(held);
        match ready {
            Ok(()) => Some(interposer_entry(lib)),
            Err(e) => {
                log::error!("DLSS: {e}, for the VR headset: FSR draws");
                None
            }
        }
    }

    /// The device opened with the DLSS extensions, when [`instance`] made the
    /// instance; `None` to open it the usual way (also when Streamline's way fails).
    pub(crate) fn request_device(
        adapter: &wgpu::Adapter,
        desc: &wgpu::DeviceDescriptor,
        limits: wgpu::Limits,
        fault: &crate::gpu_diagnostics::vulkan::Plan,
    ) -> Option<(wgpu::Device, wgpu::Queue)> {
        // (what the last device had for the presenter is not this one's)
        #[cfg(target_os = "linux")]
        PRESENTER_DEVICE.store(0, Ordering::Relaxed);
        if !opening_device(false) || !INSTANCE.load(Ordering::Relaxed) {
            return None;
        }
        let dir = folder()?;
        let lib = sl::lib(dir)?;
        // SAFETY: the hal adapter is only read here, while `adapter` lives
        let raw_adapter = unsafe { adapter.as_hal::<Vulkan>() }?;
        // (held across the opening, whose callback asks the library)
        let Some(held) = super::lock_within(&STARTED, END_WAIT) else {
            log::error!("DLSS: Streamline still busy after {END_WAIT:?}: the device opens the usual way, FSR draws");
            return None;
        };
        // `with_rr`: Ray Reconstruction's extensions too, when the device
        // has them all (it is switched on and off with the device open).
        // Whether they were added is known for sure only once it is open,
        // so RR_DEVICE is set there.
        // `with_fg` (Linux): sl-ngx's presenter's queue and extensions too
        // ([`presenter_device_extensions`]); `fg` comes back with what was
        // added for it ([`PRESENTER_DEVICE`]).
        let open = |with_rr: bool, with_fg: bool, fault: &crate::gpu_diagnostics::vulkan::Plan| {
            let mut added = Err(String::from("the device was opened without asking"));
            let mut rr = false;
            #[cfg(target_os = "linux")]
            let mut fg = 0u32;
            #[cfg(not(target_os = "linux"))]
            let fg = 0u32;
            // (the presenter's two queues share family 0, as wgpu's does)
            #[cfg(target_os = "linux")]
            static PRIORITIES: [f32; 2] = [1.0, 1.0];
            #[cfg(target_os = "linux")]
            let mut present_id = vk::PhysicalDevicePresentIdFeaturesKHR::default().present_id(true);
            #[cfg(target_os = "linux")]
            let present_id = &mut present_id;
            #[cfg(not(target_os = "linux"))]
            let _ = with_fg;
            // the driver's fault report, where it is offered (gpu_diagnostics)
            let mut fault_feature = fault.features();
            // SAFETY: features, limits and hints are the descriptor's, as
            // wgpu's own `request_device` passes them; the callback asks
            // the library with this adapter's live instance and physical
            // device, and only adds extensions, queues and features the
            // device supports, the feature structure outliving the call;
            // a refusal is wgpu-hal's panic, taken as the error while the
            // fault report or the markers are asked for (gpu_diagnostics::refusal_as_error)
            let opened = crate::gpu_diagnostics::refusal_as_error(fault.asks(), || unsafe {
                crate::geometry_memory::open_hal(
                    &raw_adapter,
                    (desc.required_features, &limits, &desc.memory_hints),
                    fault.geometry,
                    Box::new(|args| {
                        fault.add(args.extensions, args.create_info, &mut fault_feature);
                        added = device_extensions(lib, &raw_adapter).map(|mut wanted| {
                            if with_rr && let Some(extra) = rr_device_extensions(lib, &raw_adapter, &wanted) {
                                wanted.extend(extra);
                                rr = true;
                            }
                            #[cfg(windows)]
                            if let Some(extra) = super::dlss_nr::device_extensions(&raw_adapter, &wanted) {
                                wanted.extend(extra);
                            }
                            #[cfg(target_os = "linux")]
                            if with_fg
                                && let Some((extra, low_latency)) = presenter_device_extensions(lib, &raw_adapter, &wanted)
                                && let Some(family) = args.queue_create_infos.first_mut()
                            {
                                *family = family.queue_priorities(&PRIORITIES);
                                wanted.extend(extra);
                                fg = PRESENTER_QUEUE;
                                if low_latency {
                                    let info = std::mem::take(args.create_info);
                                    *args.create_info = info.push_next(present_id);
                                    fg |= PRESENTER_LOW_LATENCY2;
                                }
                            }
                            for name in wanted {
                                if !args.extensions.contains(&name) {
                                    args.extensions.push(name);
                                }
                            }
                        });
                    }),
                )
            });
            (opened, added, rr, fg)
        };
        // (an instance without Ray Reconstruction's extensions opens its
        // devices for super resolution alone: `RR_INSTANCE`)
        let with_rr = rr_forced() != Some(false) && RR_INSTANCE.load(Ordering::Relaxed);
        let with_fg = cfg!(target_os = "linux");
        // each way below asks for the geometry's queue and the driver's fault
        // report again, and one refused with them opens that way without them,
        // all else kept (gpu_diagnostics reads the device's own extension list)
        let attempt = |with_rr: bool, with_fg: bool| {
            let mut plan = *fault;
            loop {
                let tried = open(with_rr, with_fg, &plan);
                match &tried.0 {
                    Err(e) if plan.asks() => plan.refused(e),
                    _ => break tried,
                }
            }
        };
        let (mut opened, mut added, mut rr, mut fg) = attempt(with_rr, with_fg);
        // refused with the presenter's queue and extensions: without them,
        // and frame generation presents the prototype's way
        if fg != 0
            && let Err(e) = &opened
        {
            log::error!("DLSS: device with frame generation's presenter queue failed: {e}: opening it without");
            (opened, added, rr, fg) = attempt(with_rr, false);
        }
        // refused with Ray Reconstruction's extensions: super resolution's
        // alone before the usual way, so DLSS is not lost for it
        if rr && let Err(e) = &opened {
            log::error!("DLSS: device with Ray Reconstruction's extensions failed: {e}: opening it with super resolution's alone");
            (opened, added, rr, fg) = attempt(false, false);
        }
        drop(held);
        let opened = match (opened, added) {
            (Ok(opened), Ok(())) => opened,
            (Err(e), _) => {
                log::error!("DLSS: device with the DLSS extensions failed: {e}: opened the usual way, FSR draws");
                return None;
            }
            (Ok(opened), Err(e)) => {
                // the device is good, only without what DLSS needs
                log::error!("DLSS: {e} on {}: FSR draws", adapter.get_info().name);
                // SAFETY: `opened` was opened from this adapter with the
                // descriptor's features and limits
                let pair = unsafe { adapter.create_device_from_hal::<Vulkan>(opened, desc) }.ok();
                // (made through the interposer all the same: Streamline
                // attached to it)
                #[cfg(windows)]
                if let Some((device, _)) = &pair {
                    held_attached(device);
                }
                return pair;
            }
        };
        // SAFETY: as above
        match unsafe { adapter.create_device_from_hal::<Vulkan>(opened, desc) } {
            Ok(pair) => {
                #[cfg(windows)]
                held_attached(&pair.0);
                *self::opened() = Some((adapter.clone(), pair.0.clone()));
                RR_DEVICE.store(rr, Ordering::Relaxed);
                #[cfg(target_os = "linux")]
                PRESENTER_DEVICE.store(fg, Ordering::Relaxed);
                #[cfg(not(target_os = "linux"))]
                let _ = fg;
                log::info!(
                    "DLSS: device opened with the DLSS extensions on {}{}{}",
                    adapter.get_info().name,
                    if rr { ", Ray Reconstruction's included" } else { "" },
                    match fg {
                        0 => "",
                        f if f & 1 != 0 => ", with frame generation's presenter queue and Reflex",
                        _ => ", with frame generation's presenter queue",
                    }
                );
                Some(pair)
            }
            Err(e) => {
                log::error!("DLSS: device with the DLSS extensions failed: {e}: opened the usual way, FSR draws");
                None
            }
        }
    }

    /// Whether two devices are one Vulkan device. Not `==`: wgpu compares
    /// the identifier its instance gave, and the instance made after a
    /// device loss gives the same ones again (seen: Streamline stayed on the lost
    /// device, and the new one was lost at the first evaluate).
    fn same(a: &wgpu::Device, b: &wgpu::Device) -> bool {
        // SAFETY: the handle is only read and compared, never used
        let raw = |d: &wgpu::Device| unsafe { d.as_hal::<Vulkan>() }.map(|hal| hal.raw_device().handle());
        matches!((raw(a), raw(b)), (Some(a), Some(b)) if a == b)
    }

    /// DLSS started on `device`: the library told of the device (Linux),
    /// then asked whether DLSS runs on its adapter. Under the lock.
    fn start(lib: &sl::Lib, device: &wgpu::Device) -> Result<(), String> {
        ensure_init(lib)?;
        // SAFETY: the handles are only named to the library, which uses
        // them while the device lives (the clone in `Started`, or kept for
        // ever by `abandon`)
        let hal = unsafe { device.as_hal::<Vulkan>() }.ok_or("not a Vulkan device")?;
        let physical = hal.raw_physical_device();
        #[cfg(target_os = "linux")]
        {
            let info = sl::VulkanInfo::new(hal.shared_instance().raw_instance().handle(), physical, hal.raw_device().handle());
            // SAFETY: as sl_helpers_vk.h declares it, with this device's
            // live handles
            let r = sl::check(unsafe { (lib.set_vulkan_info)(&info) });
            // (a start left on a lost device was let go by that call, even
            // when the new start failed)
            ABANDONED.store(false, Ordering::Relaxed);
            if let Err(e) = r {
                shut_down(lib);
                return Err(format!("DLSS did not start: slSetVulkanInfo: {e}"));
            }
        }
        let adapter = sl::AdapterInfo::new(physical);
        // SAFETY: as sl.h declares it; `adapter` lives through the call
        let r = unsafe { (lib.is_feature_supported)(sl::FEATURE_DLSS, &adapter) };
        if r == sl::OK {
            // Windows: Reflex and PCL, when Streamline loaded them
            // ([`REFLEX_AT_START`]); the mode is given at the next frame
            // ([`apply_reflex`]), and at once for frame generation below
            #[cfg(windows)]
            if REFLEX_LOADED.load(Ordering::Relaxed) {
                // SAFETY: as below
                let (reflex, pcl) = unsafe {
                    (
                        (lib.is_feature_supported)(sl::FEATURE_REFLEX, &adapter),
                        (lib.is_feature_supported)(sl::FEATURE_PCL, &adapter),
                    )
                };
                let ok = reflex == sl::OK && pcl == sl::OK;
                REFLEX_SUPPORTED.store(ok, Ordering::Relaxed);
                if ok {
                    log::info!("DLSS: Reflex supported here");
                } else {
                    log::info!(
                        "DLSS: no Reflex here (Reflex {}, PCL {})",
                        sl::result_name(reflex),
                        sl::result_name(pcl)
                    );
                }
            }
            // frame generation: Linux's sl-ngx, and Windows' Streamline
            // when it loaded the plugin ([`FG_AT_START`])
            #[cfg(windows)]
            let asked = FG_LOADED.load(Ordering::Relaxed);
            #[cfg(not(windows))]
            let asked = true;
            if asked {
                // SAFETY: as above
                let fg = unsafe { (lib.is_feature_supported)(sl::FEATURE_DLSS_G, &adapter) };
                #[allow(unused_mut)] // Windows: Reflex too
                let mut ok = fg == sl::OK;
                #[allow(unused_mut)] // Windows: Reflex too
                let mut refused = fg;
                if !ok {
                    log::info!("DLSS: no frame generation here ({})", sl::result_name(fg));
                }
                // Windows: Reflex at least on, which frame generation
                // needs (the next frame gives the mode chosen)
                #[cfg(windows)]
                if ok {
                    let reflex = if REFLEX_SUPPORTED.load(Ordering::Relaxed) {
                        apply_reflex(lib, crate::DlssReflex::On)
                    } else {
                        Err(String::from("Reflex is not supported here"))
                    };
                    if let Err(e) = reflex {
                        log::error!("DLSS: no frame generation here: {e}");
                        ok = false;
                        refused = sl::ERROR_REFLEX_API;
                    }
                }
                FG_SUPPORTED.store(ok, Ordering::Relaxed);
                FG_REFUSED.store(refused, Ordering::Relaxed);
                if ok {
                    log::info!("DLSS: frame generation supported here");
                }
                // (how many frames it makes for one drawn. Windows: read with
                // the state of a feature that runs, `fg_present`; until then
                // not known, and none of the choices is greyed)
                #[cfg(target_os = "linux")]
                {
                    let multi = lib.presenter.as_ref().and_then(|p| p.multi.as_ref()).filter(|_| ok);
                    let card = multi.and_then(|multi| {
                        let mut most = sl::present::MultiFrame {
                            version: sl::present::MULTI_VERSION,
                            ..Default::default()
                        };
                        // SAFETY: under the lock, Streamline started on this
                        // device; `most` lives through the call
                        let r = unsafe { (multi.get)(&mut most) };
                        (r == vk::Result::SUCCESS).then_some(most.max_generated)
                    });
                    crate::fg_count::set_most(card, if multi.is_some() { crate::fg_count::FG_FRAMES_MOST } else { 1 });
                    if let Some(most) = card.filter(|_| ok) {
                        log::info!("DLSS: frame generation makes up to {most} frames for one drawn here");
                    }
                }
            }
            if RR_DEVICE.load(Ordering::Relaxed) {
                // (Streamline's answer alone: a refusal of the feature on
                // this device, RR_REFUSED, stays through a new start)
                // SAFETY: as above
                let rr = unsafe { (lib.is_feature_supported)(sl::FEATURE_DLSS_RR, &adapter) };
                RR_UNAVAILABLE.store(rr != sl::OK, Ordering::Relaxed);
                RR_KNOWN.store(true, Ordering::Relaxed);
                if rr == sl::OK {
                    log::info!("DLSS: Ray Reconstruction supported here");
                } else {
                    log::info!("DLSS: no Ray Reconstruction here ({})", sl::result_name(rr));
                }
            }
            return Ok(());
        }
        let e = if r == sl::ERROR_DRIVER_OUT_OF_DATE {
            String::from("DLSS needs a newer NVIDIA driver")
        } else {
            format!(
                "no DLSS on this device ({}): is the {SNIPPET} in {} one this driver takes?",
                sl::result_name(r),
                folder().unwrap_or("the DLSS folder")
            )
        };
        // a start that goes no further gives back what it took (it is
        // tried again at the next size)
        #[cfg(target_os = "linux")]
        shut_down(lib);
        Err(e)
    }

    /// How long ending Streamline on a device left for good waits for that
    /// device's last frames ([`end`]), and a thread that is not Streamline's own
    /// for DLSS's lock ([`let_go`]).
    const END_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

    /// Ends DLSS on a device the renderer left for good while it still
    /// works (VR's, after the runtime closed), when the next device opens
    /// ([`opening_device`]) or else at the next start: its viewports freed
    /// once its last frames are done, then `slShutdown` (the library is
    /// initialised again when next needed). The wait is bounded
    /// ([`END_WAIT`]); a device that does not finish in time, or is lost,
    /// is [`abandon`]ed instead. The lock is not held during the wait (the
    /// frames' callbacks take it, [`release`]), only for the library's
    /// calls after it: `held` is given up and taken again within
    /// [`END_WAIT`], returned; None when it could not be (`old` is then
    /// abandoned).
    fn end(
        lib: &sl::Lib,
        old: Started,
        held: std::sync::MutexGuard<'static, Option<Started>>,
        why: Ending,
    ) -> Option<std::sync::MutexGuard<'static, Option<Started>>> {
        fg_forget();
        if old.lost.get() {
            abandon(old);
            return Some(held);
        }
        // the lock let go for the wait, the old start kept outside it: the
        // callbacks find no start of theirs and leave their viewports,
        // freed below
        drop(held);
        let done = crate::device_lost::poll_guarded(
            &old.device,
            wgpu::PollType::Wait {
                submission_index: None,
                timeout: Some(END_WAIT),
            },
        );
        let Some(held) = super::lock_within(&STARTED, END_WAIT) else {
            abandon(old);
            return None;
        };
        // Another start was made during the wait, on another device (a
        // start needs a device just opened, and `old`'s is not): the
        // library let `old` go when told of that device, so nothing more
        // is called for it, and a shutdown would end the new start.
        if held.is_some() {
            log::info!("DLSS: the previous device's start was let go by the next start");
            std::mem::forget(old);
            return Some(held);
        }
        // (a loss during the wait is seen by the callback, or by the wait)
        if !matches!(done, Some(Ok(_))) || old.lost.get() {
            abandon(old);
            return Some(held);
        }
        for (id, feature) in &old.viewports {
            let viewport = sl::ViewportHandle::new(*id);
            // SAFETY: the device finished every frame (the wait above), so
            // no feature is in use; the viewport is one this start made and
            // did not free (still in its list); under the lock (`held`)
            if let Err(e) = sl::check(unsafe { (lib.free)(*feature, &viewport) }) {
                log::warn!("DLSS: slFreeResources: {e}");
            }
        }
        if let Some(fg) = &old.fg {
            let viewport = sl::ViewportHandle::new(fg.id);
            // SAFETY: as above, frame generation's viewport of this start
            if let Err(e) = sl::check(unsafe { (lib.free)(sl::FEATURE_DLSS_G, &viewport) }) {
                log::warn!("DLSS: slFreeResources (frame generation): {e}");
            }
        }
        // (on the device the start was on, still alive: the clone in `old`;
        // Streamline wants its shutdown before the device goes)
        #[cfg(windows)]
        super::dlss_nr::shutdown_device(&old.device);
        shut_down(lib);
        match why {
            Ending::Closing => log::info!(
                "DLSS shut down with its device, at exit or a switch to or from VR ({} features freed)",
                old.viewports.len()
            ),
            Ending::Moving => log::info!("DLSS ended on the previous device ({} features freed)", old.viewports.len()),
        }
        Some(held)
    }

    /// Why Streamline is [`end`]ed, for the log.
    #[derive(Clone, Copy)]
    enum Ending {
        /// its device's main renderer closed for good ([`closing`])
        Closing,
        /// another device took over ([`opening_device`], [`with_started`])
        Moving,
    }

    /// Leaves DLSS started on the device it was started on, for good: the
    /// renderer moved to another device after a device loss (or one that
    /// did not finish its frames in time, [`end`]).
    ///
    /// Not ended there. Waiting for a lost device is not bounded (a hung
    /// GPU never idles, and recovery stopped here with the lock held), and
    /// freeing on it runs commands on a device that runs none. On Linux
    /// nor needed: sl-ngx starts again beside the old start on the next
    /// device (`slSetVulkanInfo` with a new device leaves the old start
    /// without a call there). On Windows Streamline keeps the lost device
    /// until a shutdown, which would call into it: DLSS stays off until
    /// the viewer restarts ([`fresh`]). The device is kept with it (not
    /// dropped), so the Vulkan device the library holds objects on is never
    /// destroyed under it; one per device loss, the cost of not hanging.
    fn abandon(old: Started) {
        log::warn!(
            "DLSS left started on the previous device ({} features kept there): started on the new one",
            old.viewports.len()
        );
        #[cfg(target_os = "linux")]
        ABANDONED.store(true, Ordering::Relaxed);
        #[cfg(windows)]
        GIVEN_UP.store(true, Ordering::Relaxed);
        #[cfg(windows)]
        super::dlss_nr::forget_device();
        std::mem::forget(old);
    }

    /// Runs `f` with Streamline as started on `device`, whose loss its renderer
    /// sees in `lost`. With `start`, Streamline is started when it is not, and
    /// started anew when it was started on another device (a renderer
    /// made after a device loss, [`abandon`]); without, a feature of
    /// another device gets nothing. A start refused is [`FAILED`] for
    /// Preferences, whichever view asked (it is the device's refusal,
    /// [`refused_here`]); what fails after is the caller's to report. A start
    /// refused on this device is not asked again ([`REFUSED`]).
    ///
    /// Nothing on a lost device: asked before Streamline's lock is taken (a
    /// renderer left behind by the loss does not queue for the lock the
    /// next device's needs) and again once it is held (the loss may have
    /// come while it waited; `opening_device` may have taken the state).
    fn with_started<T>(
        lib: &sl::Lib,
        device: &wgpu::Device,
        lost: &DeviceLost,
        start: bool,
        f: impl FnOnce(&mut Started) -> T,
    ) -> Option<T> {
        if lost.get() {
            return None;
        }
        let mut held = started();
        if lost.get() || held.as_ref().is_some_and(|st| st.lost.get() && same(&st.device, device)) {
            return None;
        }
        // (Streamline is started only on the device opened now, read under Streamline's
        // lock: a renderer of a device closed meanwhile neither ends
        // another device's Streamline nor starts it on its own)
        let current = || opened().as_ref().is_some_and(|(_, d)| same(d, device));
        if held.as_ref().is_some_and(|st| !same(&st.device, device)) {
            if !start || !current() {
                return None;
            }
            if let Some(old) = held.take() {
                held = end(lib, old, held, Ending::Moving)?;
            }
            // (started again during the wait, on another device: not ours)
            if held.as_ref().is_some_and(|st| !same(&st.device, device)) {
                return None;
            }
        }
        if held.is_none() {
            if !start || !current() {
                return None;
            }
            let opens = OPENS.load(Ordering::Relaxed);
            if super::refused(REFUSED.load(Ordering::Relaxed), opens) {
                // (the reason is in the log already, from the refusal)
                refusal_shown();
                return None;
            }
            // NGX's first start after a driver update rebuilds its cache,
            // seconds on the render thread: setup, not a stuck card
            let begun = std::time::Instant::now();
            let setup = crate::setup_work::begin("DLSS's start");
            let counted = setup.counted();
            let started = self::start(lib, device);
            drop(setup);
            log::info!(
                "DLSS: start took {:.1} ms{}",
                begun.elapsed().as_secs_f64() * 1000.0,
                if counted { ", counted as the render thread's setup" } else { "" }
            );
            match started {
                Ok(()) => {
                    // (a refusal shown before, of this device before a
                    // retry, is over: DLSS runs, and Preferences no longer
                    // says it failed, whichever view started it)
                    working(false);
                    *held = Some(Started {
                        device: device.clone(),
                        start: STARTS.fetch_add(1, Ordering::Relaxed) + 1,
                        viewports: Vec::new(),
                        fg: None,
                        lost: lost.clone(),
                        #[cfg(target_os = "linux")]
                        presenter: None,
                        #[cfg(target_os = "linux")]
                        presenter_pauses: 0,
                    });
                }
                Err(e) => {
                    REFUSED.store(opens, Ordering::Relaxed);
                    log::error!("DLSS: {e}: FSR draws");
                    refusal_shown();
                    return None;
                }
            }
        }
        held.as_mut().map(f)
    }

    fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Linux: Reflex's sleep for the main thread ([`reflex_sleep`]): the
    /// function sl-ngx gave and the last token of its presenter, left by
    /// [`Presenter::begin`] while the presenter runs Reflex, None
    /// otherwise.
    #[cfg(target_os = "linux")]
    static SLEEP: Mutex<Option<(unsafe extern "C" fn(sl::FrameToken) -> i32, usize)>> = Mutex::new(None);

    /// Linux: what failed in the main thread's sleep, for the presenter's
    /// next frame, where Reflex then stops ([`Presenter::begin`]).
    #[cfg(target_os = "linux")]
    static SLEEP_FAILED: Mutex<Option<String>> = Mutex::new(None);

    /// Linux: the resumes owed by pause guards that went without
    /// Streamline's lock ([`PresenterPause`]'s drop): settled by the next
    /// holder of the lock ([`settle_resumes`], [`pause_presenter`]), so a
    /// busy lock never leaves the presenter paused for good.
    #[cfg(target_os = "linux")]
    static RESUMES_OWED: AtomicU32 = AtomicU32::new(0);

    /// Linux: the owed resumes ([`RESUMES_OWED`]) taken off the pauses of
    /// `st`'s presenter, under the lock; resumed when they were its last.
    #[cfg(target_os = "linux")]
    fn settle_resumes(lib: &sl::Lib, st: &mut Started) {
        let owed = RESUMES_OWED.swap(0, Ordering::Relaxed);
        if owed == 0 || st.presenter_pauses == 0 {
            return;
        }
        st.presenter_pauses = st.presenter_pauses.saturating_sub(owed);
        if st.presenter_pauses == 0
            && let (Some(fns), Some(raw)) = (lib.presenter.as_ref(), st.presenter)
        {
            // SAFETY: under the lock (the caller holds it), the presenter
            // live on this start
            unsafe { (fns.resume)(raw as *mut std::ffi::c_void) };
        }
    }

    /// Linux, sl-ngx's presenter with Reflex (frame generation, or Reflex
    /// alone): Reflex's sleep, on the main thread once a frame is handed over and before the
    /// next one reads its input, Reflex's place for it (the simulation's
    /// start; on the render thread it came after the input was read, and
    /// added to its latency). False when the presenter runs no Reflex.
    ///
    /// Outside Streamline's lock, the one call of the presenter's made
    /// there: slReflexSleep is thread safe (sl_reflex.h), sl-ngx waits
    /// outside its own locks, and the presenter's destruction waits for a
    /// sleep under way (at most 200 ms where the driver never signals), so
    /// the render thread's calls for the frame before do not queue behind
    /// the sleep.
    #[cfg(target_os = "linux")]
    pub(crate) fn reflex_sleep() -> bool {
        if SLEEP_HELD.load(Ordering::Relaxed) {
            return true;
        }
        let Some((sleep, token)) = *lock(&SLEEP) else {
            return false;
        };
        // SAFETY: the function sl-ngx gave for slReflexSleep, from the
        // library that is never closed (`sl::lib`); the token one it
        // issued, kept in its ring for some frames (its sleep reads none:
        // it is the swapchain's)
        if let Err(e) = sl::check(unsafe { sleep(token as sl::FrameToken) }) {
            *lock(&SLEEP) = None;
            *lock(&SLEEP_FAILED) = Some(format!("slReflexSleep: {e}"));
        }
        true
    }

    /// Windows: Reflex's sleep and the simulation's markers for the main
    /// thread ([`win_reflex_sleep`], [`win_simulation_end`]): Streamline's
    /// functions, left by [`Dlss::fg_begin`] while frame generation or
    /// Reflex alone runs, the main thread's calls under way, which
    /// [`shut_down`] waits for before slShutdown, and the frames whose
    /// simulation it marked.
    #[cfg(windows)]
    struct WinSleep {
        fns: Option<WinFns>,
        busy: u32,
        sim: super::SimMarks,
    }

    /// Streamline's functions the main thread calls (thread safe:
    /// sl_core_api.h, sl_reflex.h, sl_pcl.h).
    #[cfg(windows)]
    #[derive(Clone, Copy)]
    struct WinFns {
        token_of: unsafe extern "C" fn(*mut sl::FrameToken, *const u32) -> i32,
        sleep: unsafe extern "C" fn(sl::FrameToken) -> i32,
        mark: unsafe extern "C" fn(u32, sl::FrameToken) -> i32,
    }

    #[cfg(windows)]
    static WIN_SLEEP: Mutex<WinSleep> = Mutex::new(WinSleep {
        fns: None,
        busy: 0,
        sim: super::SimMarks::new(),
    });
    #[cfg(windows)]
    static WIN_SLEEP_DONE: std::sync::Condvar = std::sync::Condvar::new();

    /// Windows: what failed in the main thread's sleep, for the next
    /// [`Dlss::fg_begin`], where frame generation then reports it.
    #[cfg(windows)]
    static WIN_SLEEP_FAILED: Mutex<Option<String>> = Mutex::new(None);

    /// Windows, Streamline's frame generation or Reflex alone: Reflex's
    /// sleep, on the main thread before the frame `frame` (its packet's
    /// index) reads its input, Reflex's place for it (the simulation's
    /// start); on the render thread, at the frame's start, it came after
    /// the input was read and added to its latency. The token is asked
    /// with `frame` as its value, as [`Dlss::fg_begin`] asks it again for
    /// the markers: both name one frame. False when neither runs.
    ///
    /// Once it has slept, the frame's simulation starts: its PCL marker,
    /// here, before the input is read (Streamline's PCL guide §3, the
    /// simulation's start before its work), once a frame; its end is the
    /// hand-over's ([`win_simulation_end`]).
    ///
    /// Outside Streamline's lock: slGetNewFrameToken, slReflexSleep and
    /// slPCLSetMarker are thread safe (sl_core_api.h, sl_reflex.h,
    /// sl_pcl.h), and [`shut_down`] waits for a call under way, so the
    /// render thread's calls for the frame before do not queue behind the
    /// sleep.
    #[cfg(windows)]
    pub(crate) fn win_reflex_sleep(frame: u32) -> bool {
        let (fns, start) = {
            let mut held = lock(&WIN_SLEEP);
            let Some(fns) = held.fns else {
                return false;
            };
            held.busy += 1;
            (fns, held.sim.start(frame))
        };
        let mut token: sl::FrameToken = std::ptr::null_mut();
        // SAFETY: the functions Streamline gave, while slInit is in effect
        // (`shut_down` waits for `busy`); `token` and `frame` live through
        // the calls, the token is the library's own
        let r = sl::check(unsafe { (fns.token_of)(&mut token, &frame) })
            .map_err(|e| format!("slGetNewFrameToken: {e}"))
            .and_then(|()| sl::check(unsafe { (fns.sleep)(token) }).map_err(|e| format!("slReflexSleep: {e}")))
            .and_then(|()| {
                if start {
                    // SAFETY: as above
                    unsafe { win_mark(&fns, sl::pcl::SIMULATION_START, token) }
                } else {
                    Ok(())
                }
            });
        let mut held = lock(&WIN_SLEEP);
        held.busy -= 1;
        if let Err(e) = r {
            held.fns = None;
            // (the render thread marks the frame's simulation itself)
            held.sim.cancel(frame);
            *lock(&WIN_SLEEP_FAILED) = Some(e);
        }
        drop(held);
        WIN_SLEEP_DONE.notify_all();
        true
    }

    /// Windows, Streamline's frame generation or Reflex alone: the main
    /// thread hands the frame `frame` over to the render thread, the end of
    /// its simulation (PCL guide §3), when its sleep marked its start
    /// ([`win_reflex_sleep`]). The render thread then marks the submit's
    /// start alone ([`Dlss::fg_begin`]), for the window's frames: a photo
    /// drawn offscreen has its simulation marked, start and end, and no
    /// submit for the window. Its markers were all
    /// sent there before, together: the simulation, the main thread's
    /// work from its input to the hand-over, read as nothing to Reflex.
    /// A failure is reported as the sleep's, at the next frame's start.
    #[cfg(windows)]
    pub(crate) fn win_simulation_end(frame: u32) {
        let fns = {
            let mut held = lock(&WIN_SLEEP);
            let Some(fns) = held.fns else {
                return;
            };
            if !held.sim.end(frame) {
                return;
            }
            held.busy += 1;
            fns
        };
        let mut token: sl::FrameToken = std::ptr::null_mut();
        // SAFETY: as in `win_reflex_sleep`
        let r = sl::check(unsafe { (fns.token_of)(&mut token, &frame) })
            .map_err(|e| format!("slGetNewFrameToken: {e}"))
            // SAFETY: as above
            .and_then(|()| unsafe { win_mark(&fns, sl::pcl::SIMULATION_END, token) });
        let mut held = lock(&WIN_SLEEP);
        held.busy -= 1;
        if let Err(e) = r {
            held.fns = None;
            // (the render thread marks the frame's simulation itself)
            held.sim.take(frame);
            *lock(&WIN_SLEEP_FAILED) = Some(e);
        }
        drop(held);
        WIN_SLEEP_DONE.notify_all();
    }

    /// The PCL marker `marker` for the frame of `token`, from the main
    /// thread.
    ///
    /// # Safety
    /// `fns` are Streamline's, called while slInit is in effect (a `busy`
    /// call of [`WinSleep`]), and `token` is one it gave.
    #[cfg(windows)]
    unsafe fn win_mark(fns: &WinFns, marker: u32, token: sl::FrameToken) -> Result<(), String> {
        // SAFETY: the caller's contract
        sl::check(unsafe { (fns.mark)(marker, token) }).map_err(|e| format!("slPCLSetMarker({marker}): {e}"))
    }

    /// Windows: the main thread sleeps no more, once a sleep under way has
    /// returned (within [`END_WAIT`]); false when one has not.
    #[cfg(windows)]
    fn win_sleep_stop() -> bool {
        let mut held = lock(&WIN_SLEEP);
        held.fns = None;
        WIN_SLEEP_DONE
            .wait_timeout_while(held, END_WAIT, |h| h.busy > 0)
            .is_ok_and(|(h, _)| h.busy == 0)
    }

    /// Linux: the presenter's pace for the main thread ([`present_pace`]):
    /// the function sl-ngx gave and its presenter, left by
    /// [`Presenter::begin`] while the presenter runs, None otherwise and
    /// with AURORA_FG_PACING=0.
    #[cfg(target_os = "linux")]
    static PACE: Mutex<Option<(unsafe extern "C" fn(*mut std::ffi::c_void, u32, u64) -> vk::Result, usize)>> = Mutex::new(None);

    /// No pace for now ([`crate::dlss_fg::Backlog::holds_pace`]).
    #[cfg(target_os = "linux")]
    static PACE_HELD: AtomicBool = AtomicBool::new(false);

    /// No Reflex sleep for now: the presenter is behind, its window takes no
    /// frames. Reflex then has no frame to time, and on a card clocked down
    /// for want of work the driver's sleep grows to 32 ms: the loop, and the
    /// windows outside the viewer's, ran at 30 a second instead of 60.
    #[cfg(target_os = "linux")]
    static SLEEP_HELD: AtomicBool = AtomicBool::new(false);

    /// The longest the main thread waits on the presenter's pace; sl-ngx
    /// holds it to 2.5 of its frame intervals.
    #[cfg(target_os = "linux")]
    const PACE_WAIT: std::time::Duration = std::time::Duration::from_millis(100);

    /// AURORA_FG_PACING=0: no pace before the input (for an A/B).
    #[cfg(target_os = "linux")]
    fn fg_pacing() -> bool {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| {
            let on = std::env::var("AURORA_FG_PACING").map_or(true, |v| v.trim() != "0");
            if !on {
                log::info!("DLSS frame generation: AURORA_FG_PACING=0: no pace before the input");
            }
            on
        })
    }

    /// Linux, sl-ngx's presenter (frame generation, or Reflex alone): its pace,
    /// on the main thread before the frame `frame` reads its input. When
    /// the viewer renders faster than the presenter shows, each hand-over
    /// waited for the presenter to take the frame before it, after the
    /// input was read: about one presenter period of latency. Here the
    /// wait comes first, until the presenter has taken `frame - 1`, and
    /// the hand-over finds its queue empty.
    ///
    /// sl-ngx decides when: only while frames queue and it neither idles
    /// nor waits on the GPU (a GPU-bound or slower viewer waits here at
    /// most in short turns while frames still queue), at most [`PACE_WAIT`], and its pause, a lost device and its
    /// destruction release the wait (its gSleepers, as for Reflex's sleep;
    /// a presenter it no longer has answers at once). False when there is
    /// no pace to call.
    #[cfg(target_os = "linux")]
    pub(crate) fn present_pace(frame: u32) -> bool {
        if PACE_HELD.load(Ordering::Relaxed) {
            return false;
        }
        let Some((pace, raw)) = *lock(&PACE) else {
            return false;
        };
        // SAFETY: the function sl-ngx gave for slngxPresenterPace, from the
        // library that is never closed (`sl::lib`); sl-ngx compares the
        // handle with its live presenter before using it
        let r = unsafe { pace(raw as *mut std::ffi::c_void, frame, PACE_WAIT.as_nanos() as u64) };
        if r != vk::Result::SUCCESS && r != vk::Result::TIMEOUT {
            // (a presenter gone or failed: the next one publishes again)
            let mut held = lock(&PACE);
            if held.is_some_and(|(_, r)| r == raw) {
                *held = None;
            }
        }
        true
    }

    /// Linux: sl-ngx's presenter of frame generation on the window's
    /// surface (`sl::present`), with the two timelines its frames are
    /// handed over by: `ready`, signalled on the viewer's queue once a
    /// frame's images are written, and `released`, signalled by the
    /// presenter once it has read them. Every call but Reflex's sleep
    /// ([`reflex_sleep`]) is made under Streamline's lock, for the start
    /// it was made on: slShutdown, and
    /// slSetVulkanInfo with another device, end the presenter under that
    /// lock, after which its handle is never called again ([`Presenter::call`]).
    #[cfg(target_os = "linux")]
    pub(crate) struct Presenter {
        raw: usize,
        lib: &'static sl::Lib,
        device: wgpu::Device,
        lost: DeviceLost,
        start: u64,
        vk: ash::Device,
        ready: vk::Semaphore,
        released: vk::Semaphore,
        /// the last value given to `ready` (and `released`)
        value: u64,
        /// the value of the last frame the presenter took: `released`
        /// reaches it once it has read every frame handed over
        taken: u64,
        /// the one it took before `taken`
        taken_before: u64,
        /// whether it takes the frames as they come
        backlog: crate::dlss_fg::Backlog,
        /// Reflex in low-latency mode on the presenter's swapchain
        reflex: bool,
        /// Reflex was wanted (the device has `VK_NV_low_latency2`): off
        /// with this, one of its calls failed
        reflex_wanted: bool,
        /// destroyed, its timelines with it ([`Presenter::end`])
        ended: bool,
        /// an end refused (Streamline's lock not had): said once, tried
        /// again by the next `end`
        end_refused: bool,
        /// this frame's token, from [`Presenter::begin`], and its value
        token: Option<(usize, u32)>,
        /// a Reflex or PCL call failed: said once, then they stop
        latency_failed: bool,
        /// the mode was refused (`slReflexSetOptions`): said once, asked
        /// again each frame; the sleep and the markers go on, as on
        /// Windows (`fg_win.reflex_refused`)
        mode_refused: bool,
        /// what the presenter's thread asks before each present
        /// ([`Presenter::set_gate`]): let go once it is destroyed, and kept
        /// for good where it was not
        gate: Option<std::mem::ManuallyDrop<crate::present_gate::Side>>,
    }

    #[cfg(target_os = "linux")]
    impl Presenter {
        /// The presenter on `surface`, which no swapchain uses (renderer.rs
        /// drops the window's configured surface and makes it afresh), at
        /// `config`'s size and format. `gate`: the window's present gate,
        /// where it has one (present_gate.rs). Err with the reason: frame
        /// generation then presents the prototype's way.
        pub(crate) fn new(
            device: &wgpu::Device,
            lost: &DeviceLost,
            surface: &wgpu::Surface<'_>,
            config: &wgpu::SurfaceConfiguration,
            gate: Option<crate::present_gate::Side>,
        ) -> Result<Self, crate::dlss_fg::FgRefusal> {
            use crate::dlss_fg::FgRefusal;
            let lib = sl::loaded().ok_or_else(|| FgRefusal::Failed(String::from("no sl-ngx")))?;
            let fns = lib.presenter.as_ref().ok_or(FgRefusal::OldSlNgx)?;
            let bits = presenter_device().ok_or(FgRefusal::NoQueue)?;
            let mut made = Self::make(device, lost, surface, config, lib, fns, bits).map_err(FgRefusal::Failed)?;
            if let Some(gate) = gate {
                made.set_gate(gate);
            }
            Ok(made)
        }

        /// The presenter asks `side` before each present whether the window
        /// showed the last, and so never enters one that waits for a hidden
        /// window with no limit, holding the main thread's Reflex sleep.
        fn set_gate(&mut self, side: crate::present_gate::Side) {
            use std::ffi::c_void;
            type Shared = std::sync::Mutex<Box<dyn crate::present_gate::PresentGate>>;
            unsafe extern "C" fn shown(user: *mut c_void, ns: u64) -> u32 {
                // SAFETY: the `Shared` handed over below, held until the
                // presenter is destroyed
                let side = unsafe { &*user.cast::<Shared>() };
                crate::present_gate::with(side, |s| s.shown(std::time::Duration::from_nanos(ns))).into()
            }
            unsafe extern "C" fn present(user: *mut c_void) {
                // SAFETY: as in `shown`
                crate::present_gate::with(unsafe { &*user.cast::<Shared>() }, |s| s.tag());
            }
            let gate = sl::present::Gate {
                version: sl::present::GATE_VERSION,
                user: std::sync::Arc::as_ptr(&side).cast_mut().cast(),
                shown,
                present,
            };
            // SAFETY: under the lock, the presenter live on its start; `gate`
            // lives through the call, its `user` as long as the presenter
            // may call it (`end`)
            let r = self.call(|fns, raw| fns.set_gate.map(|f| unsafe { f(raw, &gate) })).flatten();
            if r == Some(vk::Result::SUCCESS) {
                self.gate = Some(std::mem::ManuallyDrop::new(side));
                log::info!("DLSS frame generation: sl-ngx's presenter waits for the compositor to show each frame, a bounded time");
            } else {
                log::info!("DLSS frame generation: sl-ngx's presenter waits for a hidden window in the driver ({r:?})");
            }
        }

        fn make(
            device: &wgpu::Device,
            lost: &DeviceLost,
            surface: &wgpu::Surface<'_>,
            config: &wgpu::SurfaceConfiguration,
            lib: &'static sl::Lib,
            fns: &'static sl::present::Fns,
            bits: u32,
        ) -> Result<Self, String> {
            let format = match config.format {
                wgpu::TextureFormat::Bgra8Unorm => vk::Format::B8G8R8A8_UNORM,
                wgpu::TextureFormat::Bgra8UnormSrgb => vk::Format::B8G8R8A8_SRGB,
                wgpu::TextureFormat::Rgba8Unorm => vk::Format::R8G8B8A8_UNORM,
                wgpu::TextureFormat::Rgba8UnormSrgb => vk::Format::R8G8B8A8_SRGB,
                other => return Err(format!("the window's format {other:?} is not one the presenter is given")),
            };
            // SAFETY: only the handle is read, while `surface` lives (the
            // renderer destroys the presenter before it lets the surface go)
            let raw_surface = unsafe { surface.as_hal::<Vulkan>() }
                .and_then(|s| unsafe { s.raw_native_handle() })
                .ok_or("not a Vulkan surface")?;
            // SAFETY: the device's handle, cloned: it lives as long as
            // `device`, which this holds
            let vk_device = unsafe { device.as_hal::<Vulkan>() }
                .map(|hal| hal.raw_device().clone())
                .ok_or("not a Vulkan device")?;
            let timeline = || {
                let mut kind = vk::SemaphoreTypeCreateInfo::default()
                    .semaphore_type(vk::SemaphoreType::TIMELINE)
                    .initial_value(0);
                let info = vk::SemaphoreCreateInfo::default().push_next(&mut kind);
                // SAFETY: a plain timeline semaphore on the live device
                unsafe { vk_device.create_semaphore(&info, None) }.map_err(|e| format!("a timeline semaphore: {e}"))
            };
            let ready = timeline()?;
            let released = match timeline() {
                Ok(s) => s,
                Err(e) => {
                    // SAFETY: just made, never used
                    unsafe { vk_device.destroy_semaphore(ready, None) };
                    return Err(e);
                }
            };
            let desc = sl::present::Desc {
                version: sl::present::VERSION,
                surface: raw_surface,
                queue_family: 0,
                queue_index: 1,
                device_bits: bits,
                width: config.width,
                height: config.height,
                format,
                color_space: vk::ColorSpaceKHR::SRGB_NONLINEAR,
                min_image_count: 0,
            };
            let reflex_wanted = bits & PRESENTER_LOW_LATENCY2 != 0;
            // SAFETY: under the lock, on the start running on this device;
            // `desc` lives through the call; the surface has no swapchain,
            // the queue (family 0, index 1) is used by nothing else, the
            // device was opened with what `bits` says
            let made = with_started(lib, device, lost, false, |st| unsafe {
                // counted from inside the lock: a wait on it (another
                // renderer's DLSS work) is no setup of this thread's
                let _setup = crate::setup_work::begin("DLSS frame generation's presenter");
                let mut raw = std::ptr::null_mut();
                PRESENTER_EVER.store(true, Ordering::Relaxed);
                let r = (fns.create)(&desc, &mut raw);
                if r != vk::Result::SUCCESS || raw.is_null() {
                    return Err(format!("slngxPresenterCreate: {r}"));
                }
                st.presenter = Some(raw as usize);
                st.presenter_pauses = 0;
                RESUMES_OWED.store(0, Ordering::Relaxed);
                // Reflex as the setting asks, at least On (frame generation
                // runs; NVIDIA requires it), without a frame limit: the
                // presenter's Fifo already holds the rendered frames to half
                // the refresh rate. sl-ngx gives the mode to this
                // presenter's swapchain now and whenever it changes
                // (presenter.cpp `applySleepMode`): given again here
                REFLEX_APPLIED.store(REFLEX_NONE, Ordering::Relaxed);
                // (a mode refused leaves Reflex's sleep and markers to go
                // on, the mode asked again each frame: `begin`)
                let reflex = reflex_wanted && lib.latency().is_ok();
                let mode_refused = reflex
                    && apply_reflex(lib, crate::DlssReflex::On)
                        .map_err(|e| log::error!("DLSS: {e}: Reflex's sleep and markers go on, the mode asked again"))
                        .is_err();
                Ok((raw as usize, st.start, reflex, mode_refused))
            });
            let (raw, start, reflex, mode_refused) = match made {
                Some(Ok(made)) => made,
                other => {
                    // SAFETY: never handed to the presenter
                    unsafe {
                        vk_device.destroy_semaphore(ready, None);
                        vk_device.destroy_semaphore(released, None);
                    }
                    return Err(match other {
                        Some(Err(e)) => e,
                        _ => String::from("DLSS is not started on this device"),
                    });
                }
            };
            log::info!(
                "DLSS frame generation: sl-ngx's presenter runs at {}x{}, {:?}{}",
                config.width,
                config.height,
                format,
                if reflex {
                    ", Reflex in low-latency mode"
                } else {
                    ", without Reflex"
                }
            );
            Ok(Self {
                raw,
                lib,
                device: device.clone(),
                lost: lost.clone(),
                start,
                vk: vk_device,
                ready,
                released,
                value: 0,
                taken: 0,
                taken_before: 0,
                backlog: crate::dlss_fg::Backlog::default(),
                reflex,
                reflex_wanted,
                ended: false,
                end_refused: false,
                token: None,
                latency_failed: false,
                mode_refused,
                gate: None,
            })
        }

        /// `f` with the presenter's functions and handle, under the lock,
        /// while the start it was made on runs with it: None once that
        /// start ended it (slShutdown, another device), or the device is
        /// lost.
        fn call<T>(&self, f: impl FnOnce(&sl::present::Fns, *mut std::ffi::c_void) -> T) -> Option<T> {
            let fns = self.lib.presenter.as_ref()?;
            with_started(self.lib, &self.device, &self.lost, false, |st| {
                (st.start == self.start && st.presenter == Some(self.raw)).then(|| f(fns, self.raw as *mut std::ffi::c_void))
            })
            .flatten()
        }

        /// Reflex in low-latency mode on the presenter's swapchain.
        pub(crate) fn reflex(&self) -> bool {
            self.reflex && !self.latency_failed
        }

        /// Reflex is off because one of its calls failed (the log says
        /// which), not for want of the driver's support.
        pub(crate) fn reflex_failed(&self) -> bool {
            self.latency_failed || (self.reflex_wanted && !self.reflex)
        }

        /// The frame's start on the render thread: its token, with `index`
        /// as its value, and the PCL markers up to the submit's start. The
        /// token is the frame's for DLSS too ([`Presenter::token`]).
        ///
        /// Reflex's sleep is not here: this frame's input was read on the
        /// main thread before the frame was handed over, so a sleep here
        /// added to its latency instead of taking from it. Reflex's
        /// function and the token are left for the main thread, which
        /// sleeps before it reads the next frame's input
        /// ([`reflex_sleep`]); a sleep that failed there stops Reflex here.
        pub(crate) fn begin(&mut self, index: u64) {
            self.token = None;
            if let Some(e) = lock(&SLEEP_FAILED).take() {
                self.latency_error(&e);
            }
            let lib = self.lib;
            let frame = index as u32;
            let reflex = self.reflex();
            // SAFETY: under the lock, after slInit, on this presenter's
            // start; the token is the library's own, kept by it for some
            // frames
            let r = with_started(lib, &self.device, &self.lost, false, |st| unsafe {
                if st.start != self.start {
                    return None;
                }
                // (a pause guard that went without the lock resumes it here)
                if st.presenter == Some(self.raw) {
                    settle_resumes(lib, st);
                }
                // (the mode apart: one refused leaves the frame's token,
                // markers and the main thread's sleep to go on, as on
                // Windows, `Dlss::fg_begin`)
                let mode = reflex.then(|| apply_reflex(lib, crate::DlssReflex::On));
                Some((
                    mode,
                    (|| {
                        let mut token: sl::FrameToken = std::ptr::null_mut();
                        sl::check((lib.new_frame_token)(&mut token, &frame)).map_err(|e| format!("slGetNewFrameToken: {e}"))?;
                        let mut sleep = None;
                        if reflex {
                            let f = lib.latency()?;
                            for marker in [sl::pcl::SIMULATION_START, sl::pcl::SIMULATION_END, sl::pcl::RENDER_SUBMIT_START] {
                                sl::check((f.pcl_set_marker)(marker, token)).map_err(|e| format!("slPCLSetMarker({marker}): {e}"))?;
                            }
                            sleep = Some(f.reflex_sleep);
                        }
                        Ok::<_, String>((token as usize, sleep))
                    })(),
                ))
            })
            .flatten();
            match r.as_ref().and_then(|(mode, _)| mode.as_ref()) {
                Some(Err(e)) if !self.mode_refused => {
                    self.mode_refused = true;
                    log::error!("DLSS: {e}: Reflex's sleep and markers go on, the mode asked again");
                }
                Some(Err(_)) | None => {}
                Some(Ok(())) => self.mode_refused = false,
            }
            let r = r.map(|(_, r)| r);
            // (the pace, for the main thread, while this presenter takes
            // frames on its start)
            *lock(&PACE) = self
                .lib
                .presenter
                .as_ref()
                .and_then(|fns| fns.pace)
                .filter(|_| fg_pacing() && !self.ended && matches!(r, Some(Ok(_))))
                .map(|f| (f, self.raw));
            let mut left = lock(&SLEEP);
            *left = None;
            match r {
                Some(Ok((token, sleep))) => {
                    self.token = Some((token, frame));
                    *left = sleep.map(|f| (f, token));
                }
                Some(Err(e)) => {
                    drop(left);
                    self.latency_error(&e);
                }
                None => {}
            }
        }

        /// This frame's token, for DLSS's evaluate: the one Reflex's
        /// markers and the presenter's frame name.
        pub(crate) fn token(&self) -> Option<usize> {
            self.token.map(|(t, _)| t)
        }

        fn latency_error(&mut self, e: &str) {
            if !self.latency_failed {
                self.latency_failed = true;
                log::error!("DLSS frame generation: Reflex stops: {e}");
            }
        }

        /// A PCL marker for this frame's token.
        fn mark(&mut self, marker: u32) {
            let Some((token, _)) = self.token.filter(|_| self.reflex()) else {
                return;
            };
            let lib = self.lib;
            // SAFETY: as in `begin`
            let r = with_started(lib, &self.device, &self.lost, false, |st| unsafe {
                (st.start == self.start).then(|| {
                    lib.latency().and_then(|f| {
                        sl::check((f.pcl_set_marker)(marker, token as sl::FrameToken)).map_err(|e| format!("slPCLSetMarker({marker}): {e}"))
                    })
                })
            })
            .flatten();
            if let Some(Err(e)) = r {
                self.latency_error(&e);
            }
        }

        /// Waits until the presenter has read the frame handed over with
        /// `value` (its images may be written again), at most `wait`. False
        /// past that, or on a lost device.
        fn wait_released(&self, value: u64, wait: std::time::Duration) -> bool {
            let semaphores = [self.released];
            let values = [value];
            let info = vk::SemaphoreWaitInfo::default().semaphores(&semaphores).values(&values);
            let ns = u64::try_from(wait.as_nanos()).unwrap_or(u64::MAX);
            // SAFETY: the timeline lives as long as `self`
            unsafe { self.vk.wait_semaphores(&info, ns) }.is_ok()
        }

        /// The value `released` has reached, 0 on a lost device.
        fn released_now(&self) -> u64 {
            // SAFETY: the timeline lives as long as `self`
            unsafe { self.vk.get_semaphore_counter_value(self.released) }.unwrap_or(0)
        }

        /// Whether the window takes no frames, as the presenter says it;
        /// None from an sl-ngx that does not, or once it is gone.
        fn window_blocked(&self) -> Option<bool> {
            let mut window = sl::present::Window {
                version: sl::present::WINDOW_VERSION,
                ..Default::default()
            };
            // SAFETY: under the lock, the presenter live on its start;
            // `window` lives through the call
            let r = self.call(|fns, raw| fns.get_window.map(|f| unsafe { f(raw, &mut window) }))??;
            (r == vk::Result::SUCCESS).then_some(window.blocked != 0)
        }

        /// What the frame that starts does, its images free once `released`
        /// reaches `slot` (0: free). While the window takes no frames, it
        /// is drawn only once every frame before it was released: the
        /// hand-over then never waits, and no frame is drawn for the next
        /// one to replace. An older sl-ngx does not say so: the viewer
        /// goes by the time ([`crate::dlss_fg::Backlog`]), and asks for the
        /// frame before the last one released, so that the last is
        /// presented and none waits.
        pub(crate) fn turn(&mut self, slot: u64) -> crate::dlss_fg::Turn {
            use crate::dlss_fg::{BEHIND_WAIT, KEEPS_UP, WINDOW_ASKED_EVERY};
            let from = std::time::Instant::now();
            let patience = self.backlog.patience(from);
            let mut blocked = self.window_blocked();
            let (value, wait) = match blocked {
                Some(true) => (slot.max(self.taken), BEHIND_WAIT),
                Some(false) => (slot, WINDOW_ASKED_EVERY),
                None if self.backlog.is_behind() => (slot.max(self.taken_before), BEHIND_WAIT),
                None => (slot, KEEPS_UP),
            };
            let mut room = value == 0 || self.wait_released(value, wait);
            // (the window may stop taking frames during this wait)
            while !room && blocked == Some(false) && from.elapsed() < patience {
                blocked = self.window_blocked();
                if blocked == Some(false) {
                    room = self.wait_released(value, wait);
                }
            }
            let now = std::time::Instant::now();
            let turn = self.backlog.turn(room, blocked, self.released_now(), now);
            self.hold_waits(now);
            turn
        }

        /// The main thread's waits for this presenter, as it keeps up.
        fn hold_waits(&self, now: std::time::Instant) {
            PACE_HELD.store(self.backlog.holds_pace(now), Ordering::Relaxed);
            SLEEP_HELD.store(self.backlog.is_behind(), Ordering::Relaxed);
        }

        /// Waits until the presenter has read every frame it took, at most
        /// 1 s: with [`Presenter::pause`] held, before images handed over
        /// are let go. A pause returns once nothing is queued, which an
        /// sl-ngx before its fix of the review said before the last copy
        /// was done; `released` is the presenter's own word that it was.
        /// False past that, or on a lost device.
        pub(crate) fn settle(&self) -> bool {
            self.taken == 0 || self.wait_released(self.taken, std::time::Duration::from_secs(1))
        }

        /// Hands this frame over, once its commands are submitted:
        /// `generated`, in the order they are shown (none: the rendered
        /// frame alone; more than one only where sl-ngx takes them,
        /// `fg_count::most`), and `real`, all left by the frame in the
        /// transfer source layout. `ready` is
        /// signalled after everything submitted so far. Ok(Some(value)):
        /// taken, the images are the presenter's until `released` reaches
        /// `value` ([`Presenter::turn`]); Ok(None): not taken
        /// (the presenter was paused, or still had a frame waiting after
        /// `wait`, less where one waited in vain just before:
        /// `Backlog::patience`), the images stay the viewer's. Err: the
        /// presenter is gone or failed, frame generation stops presenting
        /// through it.
        pub(crate) fn hand_over(
            &mut self,
            queue: &wgpu::Queue,
            generated: &[(&wgpu::Texture, (u32, u32))],
            real: (&wgpu::Texture, (u32, u32)),
            wait: std::time::Duration,
        ) -> Result<Option<u64>, String> {
            self.mark(sl::pcl::RENDER_SUBMIT_END);
            let image = |texture: &wgpu::Texture, (width, height): (u32, u32)| {
                // SAFETY: only the handle is read, while the texture lives
                // (the caller keeps it until the frame is released)
                unsafe { texture.as_hal::<Vulkan>() }.map(|t| sl::present::Image {
                    image: unsafe { t.raw_handle() },
                    layout: vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    width,
                    height,
                })
            };
            let none = sl::present::Image {
                image: vk::Image::null(),
                layout: vk::ImageLayout::UNDEFINED,
                width: 0,
                height: 0,
            };
            let real = image(real.0, real.1).ok_or("not a Vulkan texture")?;
            let generated = generated
                .iter()
                .map(|&(texture, size)| image(texture, size))
                .collect::<Option<Vec<_>>>()
                .ok_or("not a Vulkan texture")?;
            self.value += 1;
            let value = self.value;
            // `ready` signalled by the next submission, which comes after
            // the frame's: an empty one, made now (another thread's
            // submission taking it first is later than the frame's too)
            // SAFETY: the timeline lives as long as `self`, and is waited
            // for in `Drop` before it goes
            match unsafe { queue.as_hal::<Vulkan>() } {
                Some(hal) => hal.add_signal_semaphore(self.ready, Some(value)),
                None => return Err(String::from("not a Vulkan queue")),
            }
            queue.submit(std::iter::empty());
            let number = self.token.map_or(0, |(_, f)| f);
            let frame = sl::present::Frame {
                version: sl::present::VERSION,
                frame: number,
                generated: generated.first().copied().unwrap_or(none),
                real,
                ready: self.ready,
                ready_value: value,
                released: self.released,
                released_value: value,
            };
            let frames = sl::present::Frames {
                version: sl::present::MULTI_VERSION,
                frame: number,
                generated_count: generated.len() as u32,
                generated: generated.as_ptr(),
                real,
                ready: self.ready,
                ready_value: value,
                released: self.released,
                released_value: value,
            };
            self.mark(sl::pcl::PRESENT_START);
            let wait = wait.min(self.backlog.patience(std::time::Instant::now()));
            let wait_ns = u64::try_from(wait.as_nanos()).unwrap_or(u64::MAX);
            // SAFETY: under the lock, the presenter live on its start;
            // `frame`, `frames` and the images it points to live through the
            // call, the images and timelines as its contract asks (the
            // caller's and `self`'s)
            let r = self.call(|fns, raw| match &fns.multi {
                Some(multi) if generated.len() > 1 => unsafe { (multi.present)(raw, &frames, wait_ns) },
                _ => unsafe { (fns.present)(raw, &frame, wait_ns) },
            });
            self.mark(sl::pcl::PRESENT_END);
            self.token = None;
            match r {
                Some(vk::Result::SUCCESS) => {
                    self.taken_before = self.taken;
                    self.taken = value;
                    self.backlog.handed_set(generated.len(), std::time::Instant::now());
                    Ok(Some(value))
                }
                Some(vk::Result::TIMEOUT | vk::Result::NOT_READY) => {
                    let now = std::time::Instant::now();
                    self.backlog.not_taken(self.released_now(), now);
                    self.hold_waits(now);
                    Ok(None)
                }
                Some(r) => Err(format!("slngxPresent: {r}")),
                None => Err(String::from("the presenter was ended (Streamline shut down, or the device lost)")),
            }
        }

        /// The swapchain's size from the next frame on.
        pub(crate) fn resize(&self, width: u32, height: u32) {
            // SAFETY: under the lock, the presenter live on its start
            self.call(|fns, raw| unsafe { (fns.resize)(raw, width, height) });
        }

        /// Every frame handed over released, and nothing submitted by the
        /// presenter until the guard goes: before images handed over are
        /// let go ([`pause_presenter`] does the same for the device).
        pub(crate) fn pause(&self) -> PresenterPause {
            pause_presenter()
        }

        /// The presenter's own numbers, for the log.
        pub(crate) fn stats_line(&self) -> Option<String> {
            let st = self.stats()?;
            Some(format!(
                "the presenter took {}, skipped {}, presented {} generated and {} real, {} swapchains at {}x{}, copies {:.2} ms \
                 on the GPU, {:.1} ms between frames, {:.1} ms between two presents, low latency {}, last error {}",
                st.frames_accepted,
                st.frames_skipped,
                st.generated_presented,
                st.real_presented,
                st.swapchains_made,
                st.width,
                st.height,
                st.copy_gpu_ms,
                st.interval_ms,
                st.present_half_ms,
                st.low_latency != 0,
                st.last_error
            ))
        }

        /// The presenter's numbers, None once it is gone.
        pub(crate) fn stats(&self) -> Option<sl::present::Stats> {
            let mut stats = sl::present::Stats {
                version: sl::present::VERSION,
                ..Default::default()
            };
            // SAFETY: under the lock, the presenter live on its start;
            // `stats` lives through the call
            let r = self.call(|fns, raw| unsafe { (fns.get_stats)(raw, &mut stats) })?;
            (r == vk::Result::SUCCESS).then_some(stats)
        }

        /// The pace's numbers ([`present_pace`]), None without it or once
        /// the presenter is gone.
        pub(crate) fn pace_stats(&self) -> Option<sl::present::PaceStats> {
            let mut stats = sl::present::PaceStats {
                version: sl::present::PACE_VERSION,
                ..Default::default()
            };
            // SAFETY: under the lock, the presenter live on its start;
            // `stats` lives through the call
            let r = self.call(|fns, raw| fns.get_pace.map(|f| unsafe { f(raw, &mut stats) }))??;
            (r == vk::Result::SUCCESS).then_some(stats)
        }
    }

    #[cfg(target_os = "linux")]
    impl Presenter {
        /// The presenter destroyed (its swapchain, before the renderer
        /// lets the surface go), also on a lost device; then the
        /// timelines, once the viewer's queue is through the last signal
        /// of `ready`. False when Streamline's lock could not be had: the
        /// presenter is left running, to the start's end, and with it its
        /// timelines and every image it took, which the caller must then
        /// leave too (and the window's surface may stay its swapchain's),
        /// until an `end` that has it.
        pub(crate) fn end(&mut self) -> bool {
            if std::mem::replace(&mut self.ended, true) {
                return true;
            }
            // (the main thread sleeps no more for this presenter; a sleep
            // under way is waited for by its destruction, sl-ngx's gSleepers)
            *lock(&SLEEP) = None;
            *lock(&PACE) = None;
            PACE_HELD.store(false, Ordering::Relaxed);
            SLEEP_HELD.store(false, Ordering::Relaxed);
            // (a sleep's failure is this presenter's: the next one's Reflex
            // starts afresh)
            *lock(&SLEEP_FAILED) = None;
            if let Some(mut held) = super::lock_within(&STARTED, END_WAIT) {
                if let Some(st) = held.as_mut().filter(|st| st.start == self.start && st.presenter == Some(self.raw)) {
                    st.presenter = None;
                    st.presenter_pauses = 0;
                    RESUMES_OWED.store(0, Ordering::Relaxed);
                    if let Some(fns) = self.lib.presenter.as_ref() {
                        // SAFETY: under the lock, the presenter live on
                        // its start, taken out of it above
                        unsafe { (fns.destroy)(self.raw as *mut std::ffi::c_void) };
                        // (its thread is over)
                        drop(self.gate.take().map(std::mem::ManuallyDrop::into_inner));
                    }
                }
            } else {
                if !std::mem::replace(&mut self.end_refused, true) {
                    log::error!(
                        "DLSS frame generation: Streamline still busy: the presenter, its timelines and images are left to it until it is had"
                    );
                }
                self.ended = false;
                return false;
            }
            let semaphores = [self.ready];
            let values = [self.value];
            let info = vk::SemaphoreWaitInfo::default().semaphores(&semaphores).values(&values);
            // SAFETY: the timelines are this presenter's own; destroyed
            // only once no signal of theirs is pending (the presenter is
            // gone, the viewer's last `ready` reached)
            unsafe {
                if self.lost.get() || self.vk.wait_semaphores(&info, END_WAIT.as_nanos() as u64).is_err() {
                    log::warn!("DLSS frame generation: the presenter's timelines are left (the device did not finish)");
                    return true;
                }
                self.vk.destroy_semaphore(self.ready, None);
                self.vk.destroy_semaphore(self.released, None);
            }
            log::info!("DLSS frame generation: sl-ngx's presenter stopped");
            true
        }
    }

    #[cfg(target_os = "linux")]
    impl Drop for Presenter {
        fn drop(&mut self) {
            self.end();
        }
    }

    /// Linux: sl-ngx's presenter held paused ([`pause_presenter`]),
    /// resumed when this goes. The second field: what refused the pause
    /// (the presenter then stopped on it, and the frames it had not taken
    /// are never released).
    #[cfg(target_os = "linux")]
    pub(crate) struct PresenterPause(Option<(u64, usize)>, Option<vk::Result>);

    #[cfg(target_os = "linux")]
    impl PresenterPause {
        /// The pause refused: the presenter stopped, what it had not taken
        /// is never released.
        pub(crate) fn refused(&self) -> Option<vk::Result> {
            self.1
        }
    }

    /// Linux: sl-ngx's presenter, if one runs, paused until the guard
    /// goes: its queue idle and every frame handed over released, nothing
    /// submitted meanwhile. Around anything that waits for the whole
    /// device (a wgpu surface configured or let go: vkDeviceWaitIdle,
    /// which no other queue may be used beside) and before images handed
    /// over are let go.
    #[cfg(target_os = "linux")]
    pub(crate) fn pause_presenter() -> PresenterPause {
        let Some(lib) = sl::loaded() else {
            return PresenterPause(None, None);
        };
        let Some(fns) = lib.presenter.as_ref() else {
            return PresenterPause(None, None);
        };
        let Some(mut held) = super::lock_within(&STARTED, END_WAIT) else {
            log::warn!("DLSS frame generation: Streamline busy: the presenter is not paused around this wait");
            return PresenterPause(None, None);
        };
        let Some(st) = held.as_mut() else {
            return PresenterPause(None, None);
        };
        let Some(raw) = st.presenter else {
            return PresenterPause(None, None);
        };
        let mut refused = None;
        // (owed resumes never ran: the presenter is still paused while
        // they are settled, and this pause keeps it so)
        let paused = st.presenter_pauses > 0;
        st.presenter_pauses = st.presenter_pauses.saturating_sub(RESUMES_OWED.swap(0, Ordering::Relaxed));
        if !paused {
            // SAFETY: under the lock, the presenter live on this start
            let r = unsafe { (fns.pause)(raw as *mut std::ffi::c_void) };
            if r != vk::Result::SUCCESS {
                log::warn!("DLSS frame generation: slngxPresenterPause: {r}: the presenter stopped");
                refused = Some(r);
            }
        }
        st.presenter_pauses += 1;
        PresenterPause(Some((st.start, raw)), refused)
    }

    #[cfg(target_os = "linux")]
    impl Drop for PresenterPause {
        fn drop(&mut self) {
            let Some((start, raw)) = self.0 else {
                return;
            };
            let Some(lib) = sl::loaded() else {
                return;
            };
            let Some(mut held) = super::lock_within(&STARTED, END_WAIT) else {
                // (Streamline's lock not had: the resume is owed to the
                // next holder, `settle_resumes`)
                RESUMES_OWED.fetch_add(1, Ordering::Relaxed);
                return;
            };
            let Some(st) = held.as_mut().filter(|st| st.start == start && st.presenter == Some(raw)) else {
                return;
            };
            let paused = st.presenter_pauses > 0;
            st.presenter_pauses = st.presenter_pauses.saturating_sub(1 + RESUMES_OWED.swap(0, Ordering::Relaxed));
            if paused
                && st.presenter_pauses == 0
                && let Some(fns) = lib.presenter.as_ref()
            {
                // SAFETY: under the lock, the presenter live on this start
                unsafe { (fns.resume)(raw as *mut std::ffi::c_void) };
            }
        }
    }

    /// Frees `viewport`'s feature, when the start that made it is still
    /// the one running and its device not lost (a feature of a lost device
    /// or of an abandoned start stays with it, [`abandon`]). `lost` is
    /// asked before the lock is taken, as in [`with_started`].
    fn release(lib: &sl::Lib, lost: &DeviceLost, start: u64, viewport: u32) {
        if lost.get() {
            return;
        }
        let mut held = started();
        let Some(st) = held.as_mut().filter(|st| st.start == start && !st.lost.get()) else {
            return;
        };
        let Some(at) = st.viewports.iter().position(|(v, _)| *v == viewport) else {
            return;
        };
        let (_, feature) = st.viewports.swap_remove(at);
        let handle = sl::ViewportHandle::new(viewport);
        // Windows' frame generation's feature on the viewport, if it made
        // one (none is freed as it should); Linux's has a viewport of its
        // own ([`Started::fg`]): the frames that used it are done (`retire`)
        if fg_ready() {
            // SAFETY: as below
            if let Err(e) = sl::check(unsafe { (lib.free)(sl::FEATURE_DLSS_G, &handle) }) {
                log::error!("DLSS: freeing frame generation: {e}");
            }
        }
        // SAFETY: a viewport the running start made and has not freed (it
        // was still in its list), under the lock
        if let Err(e) = sl::check(unsafe { (lib.free)(feature, &handle) }) {
            log::error!("DLSS: freeing the feature: {e}");
        }
    }

    /// `sl::DLSSMode`
    #[derive(Clone, Copy, Debug, PartialEq)]
    #[repr(u32)]
    enum Mode {
        Performance = sl::mode::MAX_PERFORMANCE,
        Balanced = sl::mode::BALANCED,
        Quality = sl::mode::MAX_QUALITY,
        UltraPerformance = sl::mode::ULTRA_PERFORMANCE,
        Dlaa = sl::mode::DLAA,
    }

    impl Mode {
        /// The mode of a display size over a render size.
        fn of(ratio: f32) -> Mode {
            if ratio <= 1.0 {
                Mode::Dlaa
            } else if ratio <= 1.55 {
                Mode::Quality
            } else if ratio <= 1.85 {
                Mode::Balanced
            } else if ratio <= 2.5 {
                Mode::Performance
            } else {
                Mode::UltraPerformance
            }
        }
    }

    /// The render size Streamline picks for the mode of `ratio` at this display
    /// size: the guide (3.2.2) has the feature made with it "exactly as
    /// given", and Ultra Performance takes that one size alone. None when
    /// this device has no Streamline (FSR draws), is lost (`lost`, its renderer's)
    /// or Streamline gives no answer; an answer is kept per display size and
    /// mode, for the start of Streamline that gave it ([`super::Answers`]).
    pub(crate) fn optimal_size(device: &wgpu::Device, lost: &DeviceLost, display: (u32, u32), ratio: f32, rr: bool) -> Option<(u32, u32)> {
        type Key = ((u32, u32), i32, bool);
        static ASKED: Mutex<super::Answers<Key>> = Mutex::new(super::Answers::new());
        let mode = Mode::of(ratio);
        if mode == Mode::Dlaa {
            return Some(display);
        }
        // (before any lock: a device opened without Streamline, BUSY's after a
        // loss among them, never waits for DLSS's)
        if lost.get() || !opened().as_ref().is_some_and(|(_, d)| same(d, device)) {
            return None;
        }
        let key = (display, mode as i32, rr);
        // (Streamline's lock let go before ASKED's is taken: ASKED, then Streamline)
        let running = started().as_ref().filter(|st| same(&st.device, device)).map(|st| st.start);
        let mut asked = ASKED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(size) = asked.get(running, &key) {
            return Some(size);
        }
        let lib = sl::loaded()?;
        // (a start Streamline refused gives None here and is not asked again on
        // this device: with_started keeps the refusal)
        let (start, size) = with_started(lib, device, lost, true, |st| {
            // SAFETY: DLSS started on this device, under the lock
            (st.start, unsafe { sizes(lib, display, mode, rr) })
        })?;
        let size = size
            .map_err(|e| log::error!("DLSS: {e}"))
            .ok()
            .map(|[optimal, _, _]| optimal)
            .filter(|s| s.0 > 0 && s.1 > 0 && s.0 <= display.0 && s.1 <= display.1);
        log::info!("DLSS: the {mode:?} size for {}x{}: {size:?}", display.0, display.1);
        asked.put(start, key, size);
        size
    }

    /// What DLSS takes for `mode` at this display size: the render size it
    /// would pick, then the smallest and the largest. `rr`: Ray
    /// Reconstruction's, which takes its one size.
    ///
    /// # Safety
    /// Under the lock, with DLSS started.
    unsafe fn sizes(lib: &sl::Lib, display: (u32, u32), mode: Mode, rr: bool) -> Result<[(u32, u32); 3], String> {
        if rr {
            // SAFETY: the caller's contract
            let dlssd = unsafe { lib.dlssd() }?;
            let options = sl::DlssdOptions::new(mode as u32, display);
            let mut s = sl::dlssd_optimal_settings();
            // SAFETY: as sl_dlss_d.h declares it; both structs live through
            // the call
            sl::check(unsafe { (dlssd.optimal_settings)(&options, &mut s) }).map_err(|e| format!("slDLSSDGetOptimalSettings: {e}"))?;
            // RR takes no dynamic resolution: its one size
            return Ok([(s.optimal_render_width, s.optimal_render_height); 3]);
        }
        // SAFETY: the caller's contract
        let dlss = unsafe { lib.dlss() }?;
        let options = sl::DlssOptions::new(mode as u32, display);
        let mut s = sl::DlssOptimalSettings::new();
        // SAFETY: as sl_dlss.h declares it; both structs live through the
        // call
        sl::check(unsafe { (dlss.optimal_settings)(&options, &mut s) }).map_err(|e| format!("slDLSSGetOptimalSettings: {e}"))?;
        let optimal = (s.optimal_render_width, s.optimal_render_height);
        // the dynamic range defaults to the optimal size when none is
        // given, as NVIDIA's own helper does (older DLSS libraries may not
        // set it)
        let or_optimal = |size: (u32, u32)| if size.0 == 0 || size.1 == 0 { optimal } else { size };
        Ok([
            optimal,
            or_optimal((s.render_width_min, s.render_height_min)),
            or_optimal((s.render_width_max, s.render_height_max)),
        ])
    }

    /// The frame's camera as the library takes it; `None`, a neutral one
    /// for the feature's making (only its flags are read then).
    fn constants(f: Option<&Frame>, reset: bool) -> sl::Constants {
        let mut c = sl::Constants::new();
        c.depth_inverted = sl::TRUE;
        c.camera_motion_included = sl::TRUE;
        c.motion_vectors_3d = sl::FALSE;
        // the inputs' pass takes the jitter out of the vectors
        c.motion_vectors_jittered = sl::FALSE;
        c.orthographic_projection = sl::FALSE;
        c.motion_vectors_dilated = sl::FALSE;
        c.reset = sl::boolean(reset);
        // the vectors are in uv: one is the whole render size, which the
        // library multiplies them by
        c.mvec_scale = [1.0, 1.0];
        c.camera_pinhole_offset = [0.0, 0.0];
        let identity = glam::Mat4::IDENTITY.to_cols_array_2d();
        c.clip_to_lens_clip = identity;
        let Some(f) = f else {
            c.jitter_offset = [0.0, 0.0];
            c.camera_view_to_clip = identity;
            c.clip_to_camera_view = identity;
            c.clip_to_prev_clip = identity;
            c.prev_clip_to_clip = identity;
            c.camera_pos = [0.0; 3];
            c.camera_right = [1.0, 0.0, 0.0];
            c.camera_up = [0.0, 1.0, 0.0];
            c.camera_fwd = [0.0, 0.0, -1.0];
            (c.camera_near, c.camera_far, c.camera_fov, c.camera_aspect_ratio) = (0.1, 1000.0, 1.0, 1.0);
            return c;
        };
        let [sx, sy] = sign();
        c.jitter_offset = [f.jitter.x * sx, f.jitter.y * sy];
        // The header's matrices are rows that multiply a row vector: the
        // transpose of glam's, whose columns are those rows as they are.
        c.camera_view_to_clip = f.proj.to_cols_array_2d();
        c.clip_to_camera_view = f.proj.inverse().to_cols_array_2d();
        c.clip_to_prev_clip = f.motion_reproj;
        c.prev_clip_to_clip = glam::Mat4::from_cols_array_2d(&f.motion_reproj)
            .as_dmat4()
            .inverse()
            .as_mat4()
            .to_cols_array_2d();
        let world = f.view.inverse();
        c.camera_pos = f.camera_pos.to_array();
        c.camera_right = world.x_axis.truncate().normalize_or_zero().to_array();
        c.camera_up = world.y_axis.truncate().normalize_or_zero().to_array();
        c.camera_fwd = (-world.z_axis.truncate()).normalize_or_zero().to_array();
        c.camera_near = f.near;
        c.camera_far = f.far;
        c.camera_fov = f.fov_y;
        c.camera_aspect_ratio = f.proj.y_axis.y / f.proj.x_axis.x;
        c
    }

    #[repr(C)]
    #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
    struct MotionU {
        reproj: [[f32; 4]; 4],
        jitter_uv: [f32; 2],
        motion_on: f32,
        pad: f32,
    }

    /// What a feature is made with, kept to make it again.
    #[derive(Clone, Copy, PartialEq)]
    struct Shape {
        /// `sl::FEATURE_DLSS`, or `FEATURE_DLSS_RR`
        feature: u32,
        mode: Mode,
        render: (u32, u32),
        display: (u32, u32),
        /// the exposure DLSS works with: the viewer's, DLSS's own
        /// (`AURORA_DLSS_EXPOSURE=dlss`), or none (Ray Reconstruction)
        exposure: super::DlssExposure,
        /// DLSS upscales the alpha too (`AURORA_DLSS_ALPHA=1`)
        alpha: bool,
        /// `sl::DLSSPreset`, 0 for NVIDIA's own (and for Ray
        /// Reconstruction, which does not read it)
        preset: u32,
        /// Ray Reconstruction's, 0 for NVIDIA's own (and for super
        /// resolution)
        rr_preset: u32,
    }

    /// A DLSS feature: the viewport it was made for, the start that made
    /// it, and the render sizes DLSS takes.
    struct Made {
        viewport: u32,
        start: u64,
        lo: (u32, u32),
        hi: (u32, u32),
    }

    /// Makes the DLSS feature of `shape`, starting DLSS on `device` when
    /// it is not started there. `report`: the main view's, whose failure
    /// or success is what Preferences shows ([`failed`]).
    fn create(lib: &sl::Lib, device: &wgpu::Device, lost: &DeviceLost, queue: &wgpu::Queue, shape: &Shape, report: bool) -> Option<Made> {
        let Shape {
            feature: kind,
            mode,
            render,
            display,
            exposure,
            alpha,
            preset,
            rr_preset,
        } = *shape;
        let rr = kind == sl::FEATURE_DLSS_RR;
        // Debug: AURORA_DLSS_RR_FAIL=1 has Ray Reconstruction refused here,
        // to see super resolution draw in its place
        if rr && is("AURORA_DLSS_RR_FAIL", "1") {
            rr_refused("refused for a test (AURORA_DLSS_RR_FAIL=1)", report);
            return None;
        }
        // and =snapshot:<from>[-<to>] the captures' alone, those from and to
        // these, the first 1, as the video memory refuses a photo's
        // (`report` is off for nothing else that has Ray Reconstruction)
        if rr
            && !report
            && let Some(range) = std::env::var("AURORA_DLSS_RR_FAIL")
                .ok()
                .and_then(|v| super::fg_fail_range(v.trim().strip_prefix("snapshot:")?))
        {
            static MADE: AtomicU64 = AtomicU64::new(0);
            let n = MADE.fetch_add(1, Ordering::Relaxed) + 1;
            let refused = range.contains(&n);
            log::info!(
                "DLSS: a snapshot's Ray Reconstruction feature {n}, {} x {}{} (AURORA_DLSS_RR_FAIL)",
                display.0,
                display.1,
                if refused { ": refused for a test" } else { "" }
            );
            if refused {
                return None;
            }
        }
        let begun = std::time::Instant::now();
        let mut counted = false;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("DLSS feature"),
        });
        // SAFETY: under the lock, with DLSS started on this very device
        // (with_started); every struct lives through the call it is passed to;
        // the command buffer is the encoder's open one, submitted below
        // once the library recorded into it; the viewport's feature is the
        // library's until freed
        let made = with_started(lib, device, lost, true, |st| unsafe {
            // seconds the first time after a driver update (NGX's cache);
            // counted from inside the lock, so a wait on it (another
            // renderer's DLSS work) is no setup of this thread's, and
            // ended with the library's work: a submit held in the driver
            // below is a stall like a frame's
            let setup = crate::setup_work::begin("DLSS's feature creation");
            counted = setup.counted();
            let [_, mut lo, mut hi] = sizes(lib, display, mode, rr)?;
            if rr {
                // one size, the one the frames are drawn at
                (lo, hi) = (render, render);
            }
            if mode == Mode::Dlaa {
                (lo, hi) = (display, display);
            }
            if render.0 < lo.0 || render.1 < lo.1 || render.0 > hi.0 || render.1 > hi.1 {
                return Err(format!(
                    "render size {}x{} outside {mode:?}'s {}x{}..{}x{}",
                    render.0, render.1, lo.0, lo.1, hi.0, hi.1
                ));
            }
            let viewport = VIEWPORTS.fetch_add(1, Ordering::Relaxed);
            let handle = sl::ViewportHandle::new(viewport);
            // the library keeps the viewport from the options on, so every
            // failure after them frees it
            let made = (|| {
                // the model, read when the feature is made: one per mode,
                // as DLSS picks the one of the mode it runs
                if rr {
                    let dlssd = lib.dlssd()?;
                    let mut options = sl::DlssdOptions::new(mode as u32, display);
                    options.preset(rr_preset);
                    options.alpha_upscaling_enabled = sl::boolean(alpha);
                    sl::check((dlssd.set_options)(&handle, &options)).map_err(|e| format!("slDLSSDSetOptions: {e}"))?;
                } else {
                    let dlss = lib.dlss()?;
                    let mut options = sl::DlssOptions::new(mode as u32, display);
                    options.preset(preset);
                    // (the viewer's: no automatic exposure, the exposure
                    // tagged at each evaluate instead, `Dlss::evaluate`)
                    options.use_auto_exposure = sl::boolean(exposure == super::DlssExposure::Own);
                    options.alpha_upscaling_enabled = sl::boolean(alpha);
                    sl::check((dlss.set_options)(&handle, &options)).map_err(|e| format!("slDLSSSetOptions: {e}"))?;
                }
                let mut token: sl::FrameToken = std::ptr::null_mut();
                sl::check((lib.new_frame_token)(&mut token, std::ptr::null())).map_err(|e| format!("slGetNewFrameToken: {e}"))?;
                sl::check((lib.set_constants)(&constants(None, true), token, &handle)).map_err(|e| format!("slSetConstants: {e}"))?;
                // NVIDIA's Streamline (Windows) makes the feature only from
                // tagged inputs (sl.dlss's dlssBeginEvent), which exist at
                // the first evaluate, not here: slAllocateResources without
                // them leaves no feature and answers eErrorInvalidParameter.
                // The feature is then made by that first evaluate.
                let r = if cfg!(windows) {
                    0
                } else {
                    encoder.as_hal_mut::<Vulkan, _, _>(|e| match e {
                        Some(e) => (lib.allocate)(e.raw_handle(), kind, &handle),
                        None => sl::ERROR_INVALID_PARAMETER,
                    })
                };
                let what = if rr { "Ray Reconstruction" } else { "DLSS" };
                sl::check(r).map_err(|e| format!("the {what} feature for {}x{}: {e}", display.0, display.1))
            })();
            if let Err(e) = made {
                let _ = (lib.free)(kind, &handle);
                return Err(e);
            }
            st.viewports.push((viewport, kind));
            Ok(Made {
                viewport,
                start: st.start,
                lo,
                hi,
            })
        })?;
        // (a feature NGX made, or began to: frame generation's waits for a
        // reading that counts it)
        super::fg_allocated();
        match made {
            Ok(made) => {
                // outside the lock: a submit may run the callbacks that
                // free a feature (Dlss::retire), under that lock; noted for
                // the line of a device loss like the frame's (the feature's
                // creation work is a GPU job of its own)
                crate::device_lost::submit_tracked(lost, queue, lost.last_frame(), [encoder.finish()]);
                working(report);
                log::info!(
                    "DLSS: {}feature made in {:.1} ms{}",
                    if rr { "Ray Reconstruction " } else { "" },
                    begun.elapsed().as_secs_f64() * 1000.0,
                    if counted { ", counted as the render thread's setup" } else { "" }
                );
                Some(made)
            }
            Err(e) if rr => {
                rr_refused(&e, report);
                None
            }
            Err(e) => {
                failed(&e, report);
                None
            }
        }
    }

    /// Debug: `AURORA_DLSS_FAIL=<n>[,<n>]` fails those evaluates, counted
    /// from the program's first, to see DLSS made again and then given up.
    fn fails(evaluate: u64) -> bool {
        static AT: std::sync::OnceLock<Vec<u64>> = std::sync::OnceLock::new();
        AT.get_or_init(|| {
            let list = std::env::var("AURORA_DLSS_FAIL").unwrap_or_default();
            list.split(',').filter_map(|n| n.trim().parse().ok()).collect()
        })
        .contains(&evaluate)
    }

    /// Debug: `AURORA_DLSS_FG_FAIL` ([`super::fg_fail_range`]) fails this
    /// frame generation, counted from the program's first, to see it turned
    /// off after failures in a row and tried again (dlss_fg.rs `GaveUp`).
    fn fg_fails() -> bool {
        static AT: std::sync::OnceLock<Option<std::ops::RangeInclusive<u64>>> = std::sync::OnceLock::new();
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let Some(at) = AT.get_or_init(|| super::fg_fail_range(&std::env::var("AURORA_DLSS_FG_FAIL").ok()?)) else {
            return false;
        };
        at.contains(&(COUNT.fetch_add(1, Ordering::Relaxed) + 1))
    }

    /// Debug: `AURORA_DLSS_RR_TRANSPOSED=1` hands Ray Reconstruction its
    /// matrices transposed ([`Dlss::evaluate`]), read once.
    fn rr_transposed() -> bool {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| is("AURORA_DLSS_RR_TRANSPOSED", "1"))
    }

    /// How long a new display size must hold before its feature is made.
    const SETTLE: std::time::Duration = std::time::Duration::from_millis(250);

    /// Debug: `AURORA_DLSS_SETTLE=0` makes the feature at every size of a
    /// resize, as before, to time what waiting for the size saves.
    fn settles() -> bool {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| !std::env::var("AURORA_DLSS_SETTLE").is_ok_and(|v| v.trim() == "0"))
    }

    /// A window being resized has a new size at every frame, and a feature
    /// takes ~35 ms to make (measured: 1.2 s over 30 sizes): asked before
    /// [`Dlss::new`], for a display size that is not the renderer's last
    /// (`last`, each renderer its own: a second camera's window is resized
    /// too; a snapshot's sizes are not asked, they would read as a resize
    /// at every frame). Some(when to try again) while the size moves:
    /// nothing of DLSS is made meanwhile (no textures, no pipelines, no
    /// feature), FSR draws, and the renderer makes DLSS once the size has
    /// held that long.
    pub(crate) fn resizing(display: (u32, u32), last: &std::cell::Cell<Option<(u32, u32)>>) -> Option<std::time::Instant> {
        let moved = last.get().is_some_and(|d| d != display) && settles();
        last.set(Some(display));
        moved.then(|| {
            log::info!("DLSS: the size changed to {}x{}, FSR draws until it holds", display.0, display.1);
            std::time::Instant::now() + SETTLE
        })
    }

    fn active(shape: &Shape, made: &Made) {
        let (Shape { mode, render, display, .. }, Made { lo, hi, .. }) = (shape, made);
        log::info!(
            "DLSS: active, {mode:?} from {}x{} to {}x{} (Streamline takes {}x{}..{}x{})",
            render.0,
            render.1,
            display.0,
            display.1,
            lo.0,
            lo.1,
            hi.0,
            hi.1
        );
    }

    /// Evaluates of every feature since the program started.
    static EVALUATES: AtomicU64 = AtomicU64::new(0);

    #[repr(C)]
    #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
    struct GuidesU {
        inv_view_proj: [[f32; 4]; 4],
        eye: [f32; 4],
        gbuf_steps: [u32; 4],
    }

    /// Ray Reconstruction's guides (`RenderSettings::rr_guides`), at
    /// the render size, drawn from the G-buffer (shaders/dlss_guides.wgsl).
    struct Rr {
        diffuse: wgpu::TextureView,
        specular: wgpu::TextureView,
        normals: wgpu::TextureView,
        pipeline: wgpu::RenderPipeline,
        group: wgpu::BindGroup,
        buffer: wgpu::Buffer,
        /// Debug, `AURORA_DLSS_RR_SHOW=diffuse|specular|normals|roughness`:
        /// that guide drawn over DLSS's image
        show: Option<(wgpu::RenderPipeline, wgpu::BindGroup)>,
        /// `show` reads the renderer's base colour, made again with the
        /// targets ([`Dlss::rebind`])
        shows_albedo: bool,
    }

    pub(crate) struct Dlss {
        lib: &'static sl::Lib,
        /// the viewport the feature was made for (one per feature)
        viewport: u32,
        /// the start of DLSS that made it ([`STARTS`])
        start: u64,
        /// the feature exists; not after a failure retired it (nor while
        /// `remodel` makes it again)
        made: bool,
        shape: Shape,
        device: wgpu::Device,
        queue: wgpu::Queue,
        adapter: wgpu::Adapter,
        /// the scene, for its alpha
        color: wgpu::TextureView,
        /// the scene's colour made safe, what DLSS reads
        safe: wgpu::TextureView,
        depth: wgpu::TextureView,
        motion: wgpu::TextureView,
        output: wgpu::TextureView,
        pipeline: wgpu::RenderPipeline,
        group: wgpu::BindGroup,
        /// the pass that writes the scene's alpha over DLSS's; None when
        /// Streamline upscales it (`AURORA_DLSS_ALPHA=1`)
        alpha: Option<(wgpu::RenderPipeline, wgpu::BindGroup)>,
        buffer: wgpu::Buffer,
        /// frames DLSS drew since it was made
        drawn: u64,
        /// the next frame starts DLSS's history afresh
        reset: bool,
        /// the feature was made again after a failure: the next one ends DLSS
        remade: bool,
        failed: bool,
        /// the main view's: its failures are what Preferences shows
        /// ([`failed`])
        report: bool,
        /// made for a snapshot's targets ([`Dlss::new`]), or kept for them
        /// since ([`Dlss::serving`])
        snapshot: bool,
        /// its renderer's view of the device's loss: nothing of Streamline is
        /// called once it is set ([`with_started`])
        lost: DeviceLost,
        /// the feature is Ray Reconstruction's, with its guides
        rr: Option<Rr>,
        /// the viewer's exposure ([`super::DlssExposure::Viewer`]): the
        /// texture tagged `kBufferTypeExposure`, and the automatic
        /// exposure's state it is copied from at each frame
        exposure: Option<(wgpu::TextureView, wgpu::Buffer)>,
        /// this frame's token and constants, taken by frame generation
        /// ([`Dlss::generate`])
        fg_frame: Option<(usize, sl::Constants)>,
        /// Windows: the feature (viewport) evaluated once, Streamline
        /// making it at its first evaluate ([`create`])
        #[cfg(windows)]
        evaluated: Option<u32>,
        /// frame generation's own depth and motion ([`FgIn`]); None where it
        /// reads the feature's
        fg_in: Option<FgIn>,
        /// frame generation ran on the last frame ([`Dlss::generate`],
        /// Windows' [`Dlss::fg_present`] asked on): its own inputs are drawn
        /// for this one
        fg_ran: bool,
        /// Windows' frame generation, made at the present ([`Dlss::fg_begin`])
        #[cfg(windows)]
        fg_win: FgWin,
        /// Windows: optional DLSS 5 Neural Rendering pass (NGX Feature 18)
        #[cfg(windows)]
        nr: Option<super::dlss_nr::Slot>,
        /// Linux: this frame's token from sl-ngx's presenter
        /// ([`Presenter::begin`]), the one Reflex's markers name
        #[cfg(target_os = "linux")]
        frame_token: Option<usize>,
    }

    /// The depth and the motion frame generation reads under Ray
    /// Reconstruction (`Inputs::fg`). RR's own copies hold the surface its
    /// guides describe: a faint blended face (the fringe of a hair, a glass)
    /// keeps the motion of what is behind it there, and frame generation
    /// moved it with the background, smearing it beside the head while the
    /// camera turned. Its own are the nearer of that surface and the
    /// occlusion's depth with every blended face's motion (dlss_motion.wgsl
    /// `fs_motion`): RR's copies alone hold the avatar impostor cards.
    /// Drawn only on a frame after one frame generation ran on; the
    /// textures are made on the first and let go once it has been off for
    /// [`FG_IN_IDLE`] frames.
    struct FgIn {
        pipeline: wgpu::RenderPipeline,
        group: wgpu::BindGroup,
        /// its depth and its motion
        own: Option<(wgpu::TextureView, wgpu::TextureView)>,
        /// the video memory refused them: the feature's are read
        refused: bool,
        /// drawn for this frame
        drawn: bool,
        /// frames since frame generation last ran
        idle: u32,
    }

    /// Frames without frame generation before [`FgIn`]'s textures are let
    /// go: a modal's blur or a resize turns it off for a moment.
    const FG_IN_IDLE: u32 = 120;

    /// The pass of [`FgIn`] reads the occlusion's depth and the prepass's
    /// motion (`fg`), Ray Reconstruction's copies of both (`inputs`) and
    /// the frame's values (dlss_motion.wgsl `fs_motion`).
    fn fg_group(
        device: &wgpu::Device,
        pipeline: &wgpu::RenderPipeline,
        buffer: &wgpu::Buffer,
        fg: (&wgpu::TextureView, &wgpu::TextureView),
        inputs: &Inputs,
    ) -> wgpu::BindGroup {
        let view = |binding, view| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        };
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("DLSS FG inputs"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                view(0, fg.0),
                view(1, fg.1),
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: buffer.as_entire_binding(),
                },
                view(4, inputs.depth),
                view(5, inputs.motion),
            ],
        })
    }

    /// Windows' frame generation, for the main window's DLSS: this
    /// frame's token from [`Dlss::fg_begin`] to the present's end marker,
    /// and what the log says of it.
    #[cfg(windows)]
    #[derive(Default)]
    struct FgWin {
        /// the frame's token (its address), while the frame runs
        token: Option<usize>,
        /// the options asked for the frame's present: frames generated
        /// per frame drawn, 0 for off
        asked: u32,
        /// a Reflex mode Streamline refused, logged once (the sleep and
        /// the markers go on without it)
        reflex_refused: bool,
        /// presents with frame generation asked, and the state's last
        /// status, for the log
        presents: u64,
        /// the feature (viewport) presented once with frame generation
        /// asked: Streamline makes frame generation's at that present
        /// ([`Dlss::fg_presenting`]), and the room for it is asked only
        /// before ([`Dlss::fg_present`]). None once it was asked off
        /// without its memory kept: it is made again
        presented: Option<u32>,
        /// the room read before frame generation's feature is made, until
        /// the present that makes it ended ([`Dlss::fg_end`])
        making: Option<super::FgRoom>,
        /// what this frame's calls gave with frame generation asked on:
        /// the first that failed, or Ok once its state was read after the
        /// present ([`Dlss::fg_outcome`])
        outcome: Option<Result<(), String>>,
        /// the feature (viewport) of the last present without a DLSS
        /// frame that was counted ([`Dlss::fg_presenting`]): such a
        /// present (frame generation asked off, which failed) is counted
        /// once, not each time while turning it off keeps failing
        presented_bare: Option<u32>,
        status: Option<u32>,
        /// frames presented and frames drawn, running totals while it is
        /// asked on: each present's state adds the frames presented since
        /// the last read (`numFramesActuallyPresented`), for Preferences
        /// to count over a second ([`Dlss::fg_totals`])
        presented_total: u64,
        drawn_total: u64,
        /// frames the GPU can generate per frame drawn
        /// (`numFramesToGenerateMax`) and the smallest side the window
        /// may have (`minWidthOrHeight`), read before the first ask
        /// (`state_read`)
        max: u32,
        min: u32,
        state_read: bool,
        /// the depth and the motion this frame's DLSS read, copied as it
        /// read them ([`Dlss::fg_copy_inputs`]): frame generation reads
        /// them at the present, after later passes have changed the
        /// originals' layouts
        inputs: Option<[wgpu::TextureView; 2]>,
        /// those copies could not be had (the video memory refused them,
        /// or the originals cannot be copied): off for this DLSS
        inputs_held: Option<crate::dlss_fg::FgHeld>,
        /// the last present was asked off as the window is smaller than
        /// the smallest side frame generation takes (`min`)
        small: bool,
        /// the window's size at the last present asked on, and the size a
        /// status other than OK was read at: off there, tried once more
        /// after a moment, then off until the window takes another size
        /// (DLSS-G guide §14.3: on in an invalid state, it paints the frame
        /// pink)
        size: Option<(u32, u32)>,
        bad: Option<(u32, u32)>,
        /// presents in a row read with a status other than OK
        bad_run: u32,
        /// when `bad` was set, and whether that size was already tried
        /// again once ([`super::fg_retry_due`]); `ok_run` presents in a
        /// row read OK since, which give the try back
        bad_since: Option<std::time::Instant>,
        retried: bool,
        ok_run: u32,
        /// asked on once for this viewport: asked off, without its memory
        /// kept, as the feature goes ([`Dlss::retire`])
        used: bool,
        /// this viewport left Streamline's functions for the main thread's
        /// sleep ([`win_reflex_sleep`]): taken back as the feature goes
        slept: bool,
        /// a failure was logged (one line, not one a frame)
        failed: bool,
    }

    #[cfg(windows)]
    impl FgWin {
        /// The feature was made again, on a viewport of its own: frame
        /// generation went off on the old one ([`Dlss::retire`]) and was
        /// not yet asked here.
        fn another(&mut self) {
            (self.asked, self.used, self.bad) = (0, false, None);
        }
    }

    /// `view` as the library takes it, in the layout wgpu-hal leaves it
    /// in: `storage` for the one DLSS writes, else read by a shader.
    fn resource(view: &wgpu::TextureView, adapter: &wgpu::Adapter, storage: bool) -> Option<sl::Resource> {
        let texture = view.texture();
        // One guard at a time, each dropped at the end of its statement: a
        // texture's or a view's guard holds the device's snatch lock for
        // reading (wgpu-core as_hal.rs, `SnatchableResourceGuard::new`) and
        // forgets its lock trace, so a second one alive beside it panics
        // under debug assertions ("attempted to acquire a snatch lock
        // recursively"), and without them is a recursive read that can wait
        // for ever behind a writer queued in between.
        // SAFETY: the raw handle is only read, for the library to use while
        // `view` lives (the Dlss holding it outlives the evaluate, and
        // retire keeps it until its frames are done)
        let view_raw = unsafe { view.as_hal::<Vulkan>()?.raw_handle() };
        // SAFETY: as above, for the view's texture
        let image_raw = unsafe { texture.as_hal::<Vulkan>()?.raw_handle() };
        // SAFETY: only a format lookup on the adapter (not a snatchable
        // resource: its guard takes no lock)
        let format = unsafe { adapter.as_hal::<Vulkan>()?.texture_format_as_raw(texture.format()) };
        let color = texture.format().has_color_aspect();
        // (wgpu-hal's layouts: conv.rs, `derive_image_layout`)
        let layout = if storage {
            vk::ImageLayout::GENERAL
        } else if color {
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL
        } else {
            vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL
        };
        let mut usage = vk::ImageUsageFlags::empty();
        for (ours, theirs) in [
            (wgpu::TextureUsages::COPY_SRC, vk::ImageUsageFlags::TRANSFER_SRC),
            (wgpu::TextureUsages::COPY_DST, vk::ImageUsageFlags::TRANSFER_DST),
            (wgpu::TextureUsages::TEXTURE_BINDING, vk::ImageUsageFlags::SAMPLED),
            (wgpu::TextureUsages::STORAGE_BINDING, vk::ImageUsageFlags::STORAGE),
            (
                wgpu::TextureUsages::RENDER_ATTACHMENT,
                if color {
                    vk::ImageUsageFlags::COLOR_ATTACHMENT
                } else {
                    vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT
                },
            ),
        ] {
            if texture.usage().contains(ours) {
                usage |= theirs;
            }
        }
        Some(sl::Resource::image(
            image_raw,
            view_raw,
            layout,
            format,
            usage,
            texture.width(),
            texture.height(),
        ))
    }

    /// The feature `render` to `display` with the models would be made
    /// with: super resolution, or Ray Reconstruction when `rr` (its guides
    /// drawn, [`guides`]), its mode, its options and the models' presets.
    fn shape(render: (u32, u32), display: (u32, u32), (model, rr_model): (crate::DlssModel, crate::DlssRrModel), rr: bool) -> Shape {
        let mode = if render == display {
            Mode::Dlaa
        } else {
            Mode::of(display.0 as f32 / render.0.max(1) as f32)
        };
        // Debug: AURORA_DLSS_PRESET=<n> sets NVIDIA's preset number
        // whatever the setting (11 K, 12 L, 13 M; 0 NVIDIA's own)
        // (0 for Ray Reconstruction, which reads its own: a change of the
        // super resolution model then leaves its shape, and its feature, as
        // they are)
        let preset = std::env::var("AURORA_DLSS_PRESET")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(model.preset())
            * u32::from(!rr);
        // Debug: AURORA_DLSS_RR_PRESET=<n> likewise for Ray
        // Reconstruction (4 D, 5 E, 6 F; 0 NVIDIA's own)
        // (0 for super resolution, which never reads it: a change of the Ray
        // Reconstruction model then leaves its shape, and its feature, as
        // they are)
        let rr_preset = std::env::var("AURORA_DLSS_RR_PRESET")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(rr_model.preset())
            * u32::from(rr);
        Shape {
            feature: if rr { sl::FEATURE_DLSS_RR } else { sl::FEATURE_DLSS },
            mode,
            render,
            display,
            exposure: super::DlssExposure::of(rr, std::env::var("AURORA_DLSS_EXPOSURE").ok().as_deref()),
            alpha: is("AURORA_DLSS_ALPHA", "1"),
            preset,
            rr_preset,
        }
    }

    /// The G-buffer and base colour Ray Reconstruction's guides are drawn
    /// from: the renderer drew them and Streamline takes RR on `device`.
    fn guides<'a>(device: &wgpu::Device, inputs: &Inputs<'a>) -> Option<(&'a wgpu::TextureView, &'a wgpu::TextureView)> {
        match (inputs.gbuf, inputs.albedo) {
            (Some(g), Some(a)) if rr_ready_on(device) => Some((g, a)),
            _ => None,
        }
    }

    /// The guides' pass reads the depth, the G-buffer and the base colour,
    /// and the motion and the colour for the blended faces the renderer
    /// marked there (renderer.rs `RrInputs`).
    fn guides_group(
        device: &wgpu::Device,
        pipeline: &wgpu::RenderPipeline,
        buffer: &wgpu::Buffer,
        inputs: &Inputs,
        gbuf: &wgpu::TextureView,
        albedo: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        let view = |binding, view| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        };
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("DLSS guides"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                view(0, inputs.depth),
                view(1, gbuf),
                view(2, albedo),
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: buffer.as_entire_binding(),
                },
                view(5, inputs.motion),
                view(6, inputs.color),
            ],
        })
    }

    /// The debug view of one guide (`AURORA_DLSS_RR_SHOW`).
    fn show_group(device: &wgpu::Device, pipeline: &wgpu::RenderPipeline, tex: &wgpu::TextureView) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("DLSS RR show"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::TextureView(tex),
            }],
        })
    }

    /// The variable `name` holds `value`, spaces aside.
    fn is(name: &str, value: &str) -> bool {
        std::env::var(name).is_ok_and(|v| v.trim() == value)
    }

    /// The inputs' pass's bind group: what it reads of the scene.
    fn inputs_group(device: &wgpu::Device, pipeline: &wgpu::RenderPipeline, buffer: &wgpu::Buffer, inputs: &Inputs) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("DLSS inputs"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(inputs.depth),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(inputs.motion),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(inputs.color),
                },
            ],
        })
    }

    /// The alpha pass's bind group: the scene, for its alpha.
    fn alpha_group(device: &wgpu::Device, pipeline: &wgpu::RenderPipeline, color: &wgpu::TextureView) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("DLSS alpha"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(color),
            }],
        })
    }

    impl Dlss {
        /// `snapshot`: the targets of a photo or film frame, whose
        /// failures do not change what Preferences shows. `report`: the
        /// main view's, whose failures Preferences shows ([`failed`]); an
        /// external renderer's (the second camera's, an eye of VR) falls
        /// back to FSR alone, with the reason in the log. `lost`: the
        /// renderer's view of the device's loss. Made with its feature or
        /// not at all: a resize asks [`resizing`] first, and nothing is
        /// made while the size moves.
        pub fn new(
            device: &wgpu::Device,
            queue: &wgpu::Queue,
            lost: &DeviceLost,
            render: (u32, u32),
            display: (u32, u32),
            (model, rr_model): (crate::DlssModel, crate::DlssRrModel),
            inputs: &Inputs,
            snapshot: bool,
            report: bool,
        ) -> Option<Self> {
            // the caller asked `wanted`
            let report = report && !snapshot;
            if lost.get() {
                return None;
            }
            // the adapter of this very device: a renderer made after a
            // device loss has another
            let adapter = opened().as_ref().filter(|(_, d)| same(d, device)).map(|(a, _)| a.clone());
            let Some(adapter) = adapter else {
                log::info!("DLSS: wanted, but the device has no DLSS extensions: FSR draws");
                return None;
            };
            let lib = sl::loaded()?;
            // The scene's alpha is the glow amount, per frame: DLSS would
            // keep it in its history and trail it, so a pass of our own
            // copies it as FSR does (encode_alpha). Debug:
            // AURORA_DLSS_ALPHA=1 has Streamline upscale it instead, =0 leaves
            // whatever DLSS wrote (the reference of the fault).
            let ngx_alpha = is("AURORA_DLSS_ALPHA", "1");
            // Ray Reconstruction: the renderer drew its guides
            // (`RenderSettings::rr_guides`)
            let rr_inputs = guides(device, inputs);
            let texture = |label, size: (u32, u32), format, usage| {
                device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some(label),
                        size: wgpu::Extent3d {
                            width: size.0,
                            height: size.1,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage,
                        view_formats: &[],
                    })
                    .create_view(&Default::default())
            };
            // DLSS's own textures, checked apart from the render targets
            // they are made with: refused, FSR draws and the targets stand
            let drawn_and_read = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
            let ((motion, safe, output), refused) = crate::gpu_alloc::scoped(device, || {
                (
                    // (Windows: copied for frame generation, `fg_copy_inputs`)
                    texture(
                        "DLSS motion vectors",
                        render,
                        MOTION_FORMAT,
                        if cfg!(windows) {
                            drawn_and_read | wgpu::TextureUsages::COPY_SRC
                        } else {
                            drawn_and_read
                        },
                    ),
                    texture("DLSS colour", render, OUTPUT_FORMAT, drawn_and_read),
                    texture(
                        "DLSS output",
                        display,
                        OUTPUT_FORMAT,
                        wgpu::TextureUsages::STORAGE_BINDING | drawn_and_read,
                    ),
                )
            });
            if refused {
                failed("the video memory refused its textures", report);
                return None;
            }
            // Ray Reconstruction's guides, their textures, pipelines and
            // bind groups checked apart: refused, Ray Reconstruction is
            // refused (`rr_refused`), not DLSS. FSR draws until the targets
            // are made again for super resolution, at its own size
            // (`render` is Ray Reconstruction's, which super resolution may
            // not take). A snapshot's draws super resolution at once
            // instead (`snapshot_refusal`)
            let mut rr = match rr_inputs {
                Some((gbuf, albedo)) => {
                    let (rr, refused) = crate::gpu_alloc::scoped(device, || {
                        let diffuse = texture("DLSS RR diffuse albedo", render, GUIDE_FORMAT, drawn_and_read);
                        let specular = texture("DLSS RR specular albedo", render, GUIDE_FORMAT, drawn_and_read);
                        let normals = texture("DLSS RR normals", render, NORMAL_FORMAT, drawn_and_read);
                        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                            label: Some("DLSS guides"),
                            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/dlss_guides.wgsl").into()),
                        });
                        let make = |label, entry_point, constants: &[(&str, f64)], targets: &[Option<wgpu::ColorTargetState>]| {
                            use crate::pipeline_cache::CachedPipelines as _;
                            device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
                                label: Some(label),
                                layout: None,
                                vertex: wgpu::VertexState {
                                    module: &module,
                                    entry_point: Some("vs_main"),
                                    compilation_options: Default::default(),
                                    buffers: &[],
                                },
                                fragment: Some(wgpu::FragmentState {
                                    module: &module,
                                    entry_point: Some(entry_point),
                                    compilation_options: wgpu::PipelineCompilationOptions {
                                        constants,
                                        ..Default::default()
                                    },
                                    targets,
                                }),
                                primitive: Default::default(),
                                depth_stencil: None,
                                multisample: Default::default(),
                                multiview_mask: None,
                                cache: None,
                            })
                        };
                        let pipeline = make(
                            "DLSS guides",
                            "fs_main",
                            &[],
                            &[Some(GUIDE_FORMAT.into()), Some(GUIDE_FORMAT.into()), Some(NORMAL_FORMAT.into())],
                        );
                        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("DLSS guides"),
                            size: std::mem::size_of::<GuidesU>() as u64,
                            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                            mapped_at_creation: false,
                        });
                        let group = guides_group(device, &pipeline, &buffer, inputs, gbuf, albedo);
                        let shown = std::env::var("AURORA_DLSS_RR_SHOW").ok();
                        let show = shown.as_deref().map(str::trim).and_then(|name| {
                            let (tex, mode) = match name {
                                "diffuse" => (&diffuse, 0.0),
                                "specular" => (&specular, 0.0),
                                "normals" => (&normals, 1.0),
                                "roughness" => (&normals, 2.0),
                                "albedo" => (albedo, 0.0),
                                _ => return None,
                            };
                            let scale = std::env::var("AURORA_DLSS_RR_SHOW_SCALE")
                                .ok()
                                .and_then(|v| v.trim().parse::<f64>().ok())
                                .unwrap_or(0.1);
                            let pipeline = make(
                                "DLSS RR show",
                                "fs_show",
                                &[("show_mode", mode), ("show_scale", scale)],
                                &[Some(OUTPUT_FORMAT.into())],
                            );
                            let group = show_group(device, &pipeline, tex);
                            log::info!("DLSS RR: showing the {name} guide");
                            Some((pipeline, group))
                        });
                        let shows_albedo = show.is_some() && shown.as_deref().map(str::trim) == Some("albedo");
                        Rr {
                            diffuse,
                            specular,
                            normals,
                            pipeline,
                            group,
                            buffer,
                            show,
                            shows_albedo,
                        }
                    });
                    match refused {
                        false => Some(rr),
                        true if snapshot => {
                            snapshot_refusal("its guides' textures or objects were refused");
                            None
                        }
                        true => {
                            rr_refused("its guides' textures or objects were refused", report);
                            return None;
                        }
                    }
                }
                None => None,
            };
            let mut shape = shape(render, display, (model, rr_model), rr.is_some());
            if rr.is_some() {
                log::info!(
                    "DLSS: Ray Reconstruction, alpha upscaled {}, preset {}",
                    shape.alpha,
                    shape.rr_preset
                );
            } else {
                log::info!(
                    "DLSS: exposure {}, alpha upscaled {}, preset {}",
                    shape.exposure.name(),
                    shape.alpha,
                    shape.preset
                );
            }
            let made = match create(lib, device, lost, queue, &shape, report) {
                Some(made) => made,
                // a photo or film frame whose Ray Reconstruction Streamline
                // refused: super resolution at once, from the same targets
                // (a snapshot's is DLAA, whose size both take), and for
                // every capture from here, the window's Ray Reconstruction
                // left as it is; otherwise an offline film would ask
                // Streamline again at every frame, each drawn by FSR
                None if snapshot && rr.is_some() && !lost.get() => {
                    snapshot_refusal("Streamline refused its feature");
                    rr = None;
                    shape = self::shape(render, display, (model, rr_model), false);
                    create(lib, device, lost, queue, &shape, report)?
                }
                None => return None,
            };
            // Only Streamline writes the output, in commands wgpu does not see, so
            // wgpu would count it unwritten and clear it before its first
            // use, after DLSS drew into it: one black frame per feature.
            // A clear wgpu tracks, once, marks it written.
            {
                let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("DLSS output clear"),
                });
                encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("DLSS output clear"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &output,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                // (noted for the line of a device loss, device_lost.rs)
                crate::device_lost::submit_tracked(lost, queue, lost.last_frame(), [encoder.finish()]);
            }
            let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("DLSS inputs"),
                source: wgpu::ShaderSource::Wgsl(include_str!("shaders/dlss_motion.wgsl").into()),
            });
            let pass = |label, entry_point, targets: &[Option<wgpu::ColorTargetState>], depth_stencil: Option<wgpu::DepthStencilState>| {
                use crate::pipeline_cache::CachedPipelines as _;
                device.create_render_pipeline_cached(&wgpu::RenderPipelineDescriptor {
                    label: Some(label),
                    layout: None,
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs_main"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some(entry_point),
                        compilation_options: Default::default(),
                        targets,
                    }),
                    primitive: Default::default(),
                    depth_stencil,
                    multisample: Default::default(),
                    multiview_mask: None,
                    cache: None,
                })
            };
            let pipeline = pass(
                "DLSS inputs",
                "fs_main",
                &[Some(MOTION_FORMAT.into()), Some(OUTPUT_FORMAT.into())],
                None,
            );
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("DLSS inputs"),
                size: std::mem::size_of::<MotionU>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let group = inputs_group(device, &pipeline, &buffer, inputs);
            let fg_in = inputs.fg.map(|fg| {
                // (the shader writes the depth of the nearer surface)
                let depth = wgpu::DepthStencilState {
                    format: fg.0.texture().format(),
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: Default::default(),
                    bias: Default::default(),
                };
                let pipeline = pass("DLSS FG inputs", "fs_motion", &[Some(MOTION_FORMAT.into())], Some(depth));
                FgIn {
                    group: fg_group(device, &pipeline, &buffer, fg, inputs),
                    pipeline,
                    own: None,
                    refused: false,
                    drawn: false,
                    idle: 0,
                }
            });
            let alpha = (!ngx_alpha && !is("AURORA_DLSS_ALPHA", "0")).then(|| {
                let pipeline = pass(
                    "DLSS alpha",
                    "fs_alpha",
                    &[Some(wgpu::ColorTargetState {
                        format: OUTPUT_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALPHA,
                    })],
                    None,
                );
                let group = alpha_group(device, &pipeline, inputs.color);
                (pipeline, group)
            });
            // the viewer's exposure, copied each frame from the automatic
            // exposure's state (`Dlss::encode`): 1 x 1, 4 bytes
            let exposure = (shape.exposure == super::DlssExposure::Viewer).then(|| {
                let view = texture(
                    "DLSS exposure",
                    (1, 1),
                    EXPOSURE_FORMAT,
                    wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                );
                (view, inputs.exposure.clone())
            });
            active(&shape, &made);
            #[cfg(windows)]
            let nr = (!snapshot).then(|| super::dlss_nr::Slot::new(&lib.dir, device, queue, lost, display, &output, inputs.exposure));
            Some(Self {
                lib,
                viewport: made.viewport,
                start: made.start,
                made: true,
                shape,
                device: device.clone(),
                queue: queue.clone(),
                adapter,
                color: inputs.color.clone(),
                safe,
                depth: inputs.depth.clone(),
                motion,
                output,
                pipeline,
                group,
                alpha,
                buffer,
                drawn: 0,
                reset: true,
                remade: false,
                failed: false,
                report,
                snapshot,
                lost: lost.clone(),
                rr,
                exposure,
                fg_frame: None,
                #[cfg(windows)]
                evaluated: None,
                fg_in,
                fg_ran: false,
                #[cfg(windows)]
                fg_win: FgWin::default(),
                #[cfg(windows)]
                nr,
                #[cfg(target_os = "linux")]
                frame_token: None,
            })
        }

        /// The upscaled image, HDR, at the display size.
        pub fn output(&self) -> &wgpu::TextureView {
            &self.output
        }

        /// This DLSS would be made again as it is from `inputs`: same
        /// device, sizes, models and kind (Ray Reconstruction's guides or
        /// none), and not failed. The feature keys on those alone
        /// (Streamline takes the textures at each evaluate), so the targets'
        /// remake keeps it ([`Dlss::rebind`]) instead of making it again
        /// (~35 ms).
        pub fn fits(
            &self,
            device: &wgpu::Device,
            render: (u32, u32),
            display: (u32, u32),
            models: (crate::DlssModel, crate::DlssRrModel),
            inputs: &Inputs,
        ) -> bool {
            !self.failed && same(&self.device, device) && self.shape == shape(render, display, models, guides(device, inputs).is_some())
        }

        /// Reads the scene from `inputs` (the targets made again at the same
        /// size), keeping the feature and DLSS's own textures. The views
        /// let go are held until the frames already submitted are done: the
        /// last evaluate reads the depth through Streamline, which wgpu does not
        /// see.
        pub fn rebind(&mut self, inputs: &Inputs) {
            self.group = inputs_group(&self.device, &self.pipeline, &self.buffer, inputs);
            if let Some((_, state)) = &mut self.exposure {
                *state = inputs.exposure.clone();
            }
            #[cfg(windows)]
            if let Some(nr) = &mut self.nr {
                nr.rebind(inputs.exposure);
            }
            if let Some((pipeline, group)) = &mut self.alpha {
                *group = alpha_group(&self.device, pipeline, inputs.color);
            }
            // `fits` kept the kind: guides drawn exactly when RR is
            if let (Some(rr), Some((gbuf, albedo))) = (&mut self.rr, guides(&self.device, inputs)) {
                rr.group = guides_group(&self.device, &rr.pipeline, &rr.buffer, inputs, gbuf, albedo);
                if let (Some((pipeline, group)), true) = (&mut rr.show, rr.shows_albedo) {
                    *group = show_group(&self.device, pipeline, albedo);
                }
            }
            // (`fits` kept the kind, and with it whether frame generation
            // has inputs of its own; its textures, at the render size, stay.
            // Without them now, they go with the views below: the last
            // frame generation read them through Streamline too)
            let fg_own = match (&mut self.fg_in, inputs.fg) {
                (Some(fg), Some(read)) => {
                    fg.group = fg_group(&self.device, &fg.pipeline, &self.buffer, read, inputs);
                    fg.drawn = false;
                    None
                }
                (Some(_), None) => self.fg_in.take().and_then(|fg| fg.own),
                (None, _) => None,
            };
            let held = (
                std::mem::replace(&mut self.color, inputs.color.clone()),
                std::mem::replace(&mut self.depth, inputs.depth.clone()),
                fg_own,
            );
            self.queue.on_submitted_work_done(move || drop(held));
            self.reset = true;
        }

        /// The bytes of DLSS's own textures, Ray Reconstruction's guides
        /// included (wgpu's counters measure the TAA history without a DLSS
        /// kept, `Backend::remake_taa`). Without frame generation's own
        /// inputs ([`FgIn`]): the count sizes the photos, which have none.
        pub fn bytes(&self) -> u64 {
            let guides = self.rr.as_ref().map(|rr| [&rr.diffuse, &rr.specular, &rr.normals]);
            [&self.motion, &self.safe, &self.output]
                .into_iter()
                .chain(guides.into_iter().flatten())
                .map(|view| {
                    let t = view.texture();
                    u64::from(t.width()) * u64::from(t.height()) * u64::from(t.format().block_copy_size(None).unwrap_or(0))
                })
                .sum()
        }

        /// Ray Reconstruction draws the frames, on top of the
        /// renderer's own ray-tracing denoisers.
        pub fn rr_on(&self) -> bool {
            self.rr.is_some() && self.on()
        }

        /// DLSS draws the frames: it has a feature and has not failed.
        pub fn on(&self) -> bool {
            self.made && !self.failed
        }

        /// Made at the display size: DLAA, not super resolution (what the
        /// reports name, `RenderStats::dlss_drawing`).
        pub fn dlaa(&self) -> bool {
            self.shape.mode == Mode::Dlaa
        }

        /// Given up for its size: its renderer lets it go, and with it the
        /// feature and DLSS's textures ([`Dlss::retire`] once its frames
        /// are done), FSR drawing from here.
        pub fn failed(&self) -> bool {
            self.failed
        }

        /// What a DLSS kept by a remake of the targets serves now
        /// ([`Dlss::new`]'s `snapshot` and `report`): one made for a
        /// snapshot's targets and kept for the window's reports again, and
        /// the reverse.
        pub fn serving(&mut self, snapshot: bool, report: bool) {
            (self.snapshot, self.report) = (snapshot, report && !snapshot);
        }

        /// Made for, or kept for, a snapshot's targets.
        pub fn snapshot(&self) -> bool {
            self.snapshot
        }

        /// The device this DLSS was made on is still the one opened for
        /// Streamline: a renderer left behind by a device loss must not take Streamline
        /// back from the new one ([`with_started`] starts Streamline anew on another
        /// device).
        fn ours(&self) -> bool {
            opened().as_ref().is_some_and(|(_, d)| same(d, &self.device))
        }

        /// The feature made again with `models` (Preferences' model lists):
        /// the sizes, DLSS's textures and the targets stay, as the model
        /// is read only when the feature is made (guide 3.12). Only the
        /// kind drawn counts: super resolution's model for super
        /// resolution, Ray Reconstruction's for Ray Reconstruction. A
        /// failed DLSS is tried once more. The old feature is released once
        /// its frames are done ([`Dlss::retire`]).
        pub fn remodel(&mut self, models: (crate::DlssModel, crate::DlssRrModel)) {
            let shape = shape(self.shape.render, self.shape.display, models, self.rr.is_some());
            // (on a lost device nothing is made again: the renderer goes)
            if (shape == self.shape && !self.failed) || self.lost.get() {
                return;
            }
            if !self.ours() {
                self.failed = true;
                return;
            }
            self.retire();
            // (not released a second time when dropped)
            self.made = false;
            (self.shape, self.failed, self.remade) = (shape, false, false);
            match create(self.lib, &self.device, &self.lost, &self.queue, &self.shape, self.report) {
                Some(made) => {
                    active(&self.shape, &made);
                    (self.viewport, self.start, self.made, self.reset) = (made.viewport, made.start, true, true);
                    #[cfg(windows)]
                    self.fg_win.another();
                }
                None => self.failed = true,
            }
        }

        /// The inputs' pass into `encoder`, then DLSS's own commands, to be
        /// submitted right after `encoder`'s, nothing between (dlss_wgpu:
        /// anything else is undefined behaviour). None on a frame DLSS
        /// failed: the feature is made again once, for the next frame, and
        /// a second failure ends DLSS for this size. None on a lost device,
        /// with nothing retired or made again on it (nor any failure for
        /// Preferences): the renderer goes with the device.
        pub fn encode(&mut self, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, f: &Frame) -> Option<wgpu::CommandBuffer> {
            if !self.on() || self.lost.get() {
                return None;
            }
            let size = glam::Vec2::new(self.render().0 as f32, self.render().1 as f32);
            let u = MotionU {
                reproj: f.motion_reproj,
                jitter_uv: (f.jitter / size).to_array(),
                motion_on: if f.motion_on { 1.0 } else { 0.0 },
                pad: 0.0,
            };
            queue.write_buffer(&self.buffer, 0, bytemuck::bytes_of(&u));
            {
                let target = |view| {
                    Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })
                };
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("DLSS inputs"),
                    color_attachments: &[target(&self.motion), target(&self.safe)],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &self.group, &[]);
                pass.draw(0..3, 0..1);
            }
            if let Some(rr) = &self.rr {
                let u = GuidesU {
                    inv_view_proj: (f.proj * f.view).inverse().to_cols_array_2d(),
                    eye: f.camera_pos.extend(1.0).to_array(),
                    gbuf_steps: [f.gbuf_steps[0], f.gbuf_steps[1], 0, 0],
                };
                queue.write_buffer(&rr.buffer, 0, bytemuck::bytes_of(&u));
                let target = |view| {
                    Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })
                };
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("DLSS guides"),
                    color_attachments: &[target(&rr.diffuse), target(&rr.specular), target(&rr.normals)],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&rr.pipeline);
                pass.set_bind_group(0, &rr.group, &[]);
                pass.draw(0..3, 0..1);
            }
            // the viewer's exposure: the last frame's, which the automatic
            // exposure measured from DLSS's image (renderer.rs), eased over
            // seconds, so a frame behind changes nothing that shows
            if let Some((view, state)) = &self.exposure {
                encoder.copy_buffer_to_texture(
                    wgpu::TexelCopyBufferInfo {
                        buffer: state,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: crate::exposure::STATE_WHOLE_OFFSET,
                            bytes_per_row: None,
                            rows_per_image: None,
                        },
                    },
                    view.texture().as_image_copy(),
                    wgpu::Extent3d {
                        width: 1,
                        height: 1,
                        depth_or_array_layers: 1,
                    },
                );
            }
            self.fg_frame = None;
            self.fg_inputs(encoder);
            #[cfg(windows)]
            self.fg_copy_inputs(encoder);
            // NVIDIA's Streamline (Windows) makes the feature at its first
            // evaluate ([`create`]), each feature's (a new one after a
            // model change or a failed evaluate, one per photo or film
            // frame); on Linux `create` made it, and an evaluate is a
            // frame's work
            // (counted in `evaluate`, under the lock; a failed evaluate,
            // which may have stopped before Streamline's, leaves the next
            // counted)
            #[cfg(windows)]
            if let Some(nr) = &mut self.nr {
                nr.prepare(queue, encoder);
            }
            let commands = self.evaluate(encoder, f);
            #[cfg(windows)]
            if commands.is_ok() {
                // (its memory taken just now, not at `create`: the next
                // reading of the video memory must begin after it)
                if self.evaluated != Some(self.viewport) {
                    super::fg_allocated();
                }
                self.evaluated = Some(self.viewport);
            }
            match commands {
                Ok((commands, token, constants)) => {
                    self.fg_frame = Some((token, constants));
                    // drawing: what Preferences shows is no failure (one of
                    // a DLSS before this, or of a snapshot's, is over)
                    working(self.report);
                    if self.snapshot && self.rr.is_some() {
                        let (width, height) = self.shape.display;
                        snapshot_rr().drawn(u64::from(width) * u64::from(height));
                    }
                    self.reset = false;
                    self.drawn += 1;
                    if self.drawn == 1 || self.drawn.is_multiple_of(600) {
                        log::info!("DLSS: {} frames drawn", self.drawn);
                    }
                    Some(commands)
                }
                Err(e) => {
                    // (the loss found by this very evaluate)
                    if self.lost.get() {
                        return None;
                    }
                    // Ray Reconstruction failing again: super resolution
                    // draws instead (RR_REFUSED makes the renderer remake
                    // DLSS without it). A snapshot's fails at once, its
                    // first failure a refusal for every capture, as a
                    // refused feature is: its DLSS is made per capture, so
                    // a second failure would never come, and a film would
                    // make it again at every frame
                    if (self.remade || self.snapshot) && self.rr.is_some() && self.ours() {
                        let why = format!("evaluate failed after {} frames: {e}", self.drawn);
                        if self.snapshot {
                            snapshot_refusal(&why);
                        } else {
                            rr_refused(&why, self.report);
                        }
                        self.failed = true;
                        return None;
                    }
                    if self.remade || !self.ours() {
                        failed(&format!("evaluate failed after {} frames: {e}, from here", self.drawn), self.report);
                        self.failed = true;
                        return None;
                    }
                    log::error!(
                        "DLSS: evaluate failed after {} frames: {e}: FSR draws this frame, the feature is made again",
                        self.drawn
                    );
                    self.remade = true;
                    self.retire();
                    // (not released a second time when dropped)
                    self.made = false;
                    match create(self.lib, &self.device, &self.lost, &self.queue, &self.shape, self.report) {
                        Some(made) => {
                            (self.viewport, self.start, self.made, self.reset) = (made.viewport, made.start, true, true);
                            #[cfg(windows)]
                            self.fg_win.another();
                        }
                        None => self.failed = true,
                    }
                    None
                }
            }
        }

        /// The scene's alpha of this frame over the one DLSS wrote, into
        /// the encoder submitted after DLSS's commands.
        pub fn encode_alpha(&self, encoder: &mut wgpu::CommandEncoder) {
            let show = self.rr.as_ref().and_then(|rr| rr.show.as_ref());
            let Some((pipeline, group)) = show.or(self.alpha.as_ref()) else {
                return;
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("DLSS alpha"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.output,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        }

        fn render(&self) -> (u32, u32) {
            self.shape.render
        }

        fn evaluate(
            &mut self,
            encoder: &mut wgpu::CommandEncoder,
            f: &Frame,
        ) -> Result<(wgpu::CommandBuffer, usize, sl::Constants), String> {
            if fails(EVALUATES.fetch_add(1, Ordering::Relaxed) + 1) {
                return Err(String::from("AURORA_DLSS_FAIL"));
            }
            let lost = "a texture is not Vulkan's";
            // the library reads these through the tags' pointers, during
            // the tag call
            let mut color = resource(&self.safe, &self.adapter, false).ok_or(lost)?;
            let mut depth = resource(&self.depth, &self.adapter, false).ok_or(lost)?;
            let mut motion = resource(&self.motion, &self.adapter, false).ok_or(lost)?;
            let mut output = resource(&self.output, &self.adapter, true).ok_or(lost)?;
            let mut exposure = match &self.exposure {
                Some((view, _)) => Some(resource(view, &self.adapter, false).ok_or(lost)?),
                None => None,
            };
            let mut guides = match &self.rr {
                Some(rr) => Some((
                    resource(&rr.diffuse, &self.adapter, false).ok_or(lost)?,
                    resource(&rr.specular, &self.adapter, false).ok_or(lost)?,
                    resource(&rr.normals, &self.adapter, false).ok_or(lost)?,
                )),
                None => None,
            };
            // NVIDIA's RR guide (3.4.9): "All matrices are Row Major Order
            // and use left multiplication", a row vector times the matrix
            // (Streamline's `float4x4`). That matrix is the transpose of
            // glam's, which takes a column vector, and its rows are glam's
            // columns: glam's own column array, as `constants` hands the
            // projection. Without jitter (`f.proj` has none). Debug:
            // AURORA_DLSS_RR_TRANSPOSED=1 hands the transpose instead
            let major = |m: glam::Mat4| {
                if rr_transposed() {
                    m.transpose().to_cols_array_2d()
                } else {
                    m.to_cols_array_2d()
                }
            };
            fn read(view: &wgpu::TextureView) -> wgpu::TextureTransition<&wgpu::Texture> {
                wgpu::TextureTransition {
                    texture: view.texture(),
                    selector: None,
                    state: wgpu::TextureUses::RESOURCE,
                }
            }
            encoder.transition_resources(
                std::iter::empty(),
                [
                    read(&self.safe),
                    read(&self.depth),
                    read(&self.motion),
                    wgpu::TextureTransition {
                        texture: self.output.texture(),
                        selector: None,
                        state: wgpu::TextureUses::STORAGE_READ_WRITE,
                    },
                ]
                .into_iter()
                .chain(
                    self.rr
                        .iter()
                        .flat_map(|rr| [read(&rr.diffuse), read(&rr.specular), read(&rr.normals)]),
                )
                .chain(self.exposure.iter().map(|(view, _)| read(view))),
            );
            let mut own = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("DLSS") });
            let (render, display) = (self.render(), self.shape.display);
            let extent = |(width, height): (u32, u32)| sl::Extent {
                top: 0,
                left: 0,
                width,
                height,
            };
            let mut constants = constants(Some(f), f.reset || self.reset);
            // Ray Reconstruction reads the camera from the options, set
            // each frame with the shape's own values (the library makes the
            // feature again only when those change)
            let rr_options = self.rr.as_ref().map(|_| {
                if rr_transposed() {
                    constants.camera_view_to_clip = major(f.proj);
                }
                let mut options = sl::DlssdOptions::new(self.shape.mode as u32, display);
                options.preset(self.shape.rr_preset);
                options.alpha_upscaling_enabled = sl::boolean(self.shape.alpha);
                options.world_to_camera_view = major(f.view);
                options.camera_view_to_world = major(f.view.inverse());
                options
            });
            let handle = sl::ViewportHandle::new(self.viewport);
            let lib = self.lib;
            let mut frame: sl::FrameToken = std::ptr::null_mut();
            // SAFETY: under the lock, only when the start running is the
            // one that made this feature (so its viewport is live); every
            // struct and the resources the tags point at are locals that
            // outlive the calls, whose views the Dlss holds; the command
            // buffer is `own`'s open one, which is submitted right after
            // the encoder's (dlss_wgpu's order)
            let r = with_started(lib, &self.device, &self.lost, false, |st| unsafe {
                if st.start != self.start {
                    return None;
                }
                // Windows: the feature's first evaluate, where Streamline
                // makes it, counted from inside the lock (a wait on it is
                // no setup of this thread's)
                #[cfg(windows)]
                let _setup = (self.evaluated != Some(self.viewport)).then(|| crate::setup_work::begin("DLSS's first frame"));
                Some(own.as_hal_mut::<Vulkan, _, _>(|e| {
                    let cmd = e.ok_or("not a Vulkan encoder")?.raw_handle();
                    // Windows' frame generation: the frame's own token,
                    // which its present markers name ([`Dlss::fg_begin`])
                    #[cfg(windows)]
                    let given = self.fg_win.token;
                    // Linux: sl-ngx's presenter's, for the same reason
                    // ([`Dlss::set_frame_token`])
                    #[cfg(target_os = "linux")]
                    let given = self.frame_token;
                    #[cfg(not(any(windows, target_os = "linux")))]
                    let given: Option<usize> = None;
                    let token = match given {
                        Some(token) => token as sl::FrameToken,
                        None => {
                            let mut token: sl::FrameToken = std::ptr::null_mut();
                            sl::check((lib.new_frame_token)(&mut token, std::ptr::null()))
                                .map_err(|e| format!("slGetNewFrameToken: {e}"))?;
                            token
                        }
                    };
                    frame = token;
                    sl::check((lib.set_constants)(&constants, token, &handle)).map_err(|e| format!("slSetConstants: {e}"))?;
                    if let Some(options) = &rr_options {
                        let dlssd = lib.dlssd()?;
                        sl::check((dlssd.set_options)(&handle, options)).map_err(|e| format!("slDLSSDSetOptions: {e}"))?;
                    }
                    // (with Windows' frame generation loaded, valid until
                    // the present: the library would copy them otherwise
                    // once frame generation has read them at a present;
                    // its own are the copies `fg_present` tags after)
                    let fg_copy = |tag: sl::ResourceTag| {
                        if cfg!(windows) && given.is_some() {
                            tag.until_present()
                        } else {
                            tag
                        }
                    };
                    let mut tags = vec![
                        sl::ResourceTag::new(&mut color, sl::buffer::SCALING_INPUT_COLOR, extent(render)),
                        fg_copy(sl::ResourceTag::new(&mut depth, sl::buffer::DEPTH, extent(render))),
                        fg_copy(sl::ResourceTag::new(&mut motion, sl::buffer::MOTION_VECTORS, extent(render))),
                        sl::ResourceTag::new(&mut output, sl::buffer::SCALING_OUTPUT_COLOR, extent(display)),
                    ];
                    if let Some((diffuse, specular, normals)) = &mut guides {
                        tags.extend([
                            sl::ResourceTag::new(diffuse, sl::buffer::ALBEDO, extent(render)),
                            sl::ResourceTag::new(specular, sl::buffer::SPECULAR_ALBEDO, extent(render)),
                            sl::ResourceTag::new(normals, sl::buffer::NORMAL_ROUGHNESS, extent(render)),
                        ]);
                    }
                    // the viewer's exposure: tagged, DLSS works with it
                    // instead of its own (Streamline's DLSS guide, §4.0)
                    if let Some(exposure) = &mut exposure {
                        tags.push(sl::ResourceTag::new(exposure, sl::buffer::EXPOSURE, extent((1, 1))));
                    }
                    sl::check((lib.set_tag_for_frame)(token, &handle, tags.as_ptr(), tags.len() as u32, cmd))
                        .map_err(|e| format!("slSetTagForFrame: {e}"))?;
                    let inputs = [(&raw const handle).cast::<sl::Base>()];
                    sl::check((lib.evaluate)(self.shape.feature, token, inputs.as_ptr(), inputs.len() as u32, cmd))
                        .map_err(|e| format!("slEvaluateFeature: {e}"))
                }))
            })
            .flatten()
            .ok_or("DLSS is no longer started for this feature")?;
            r?;
            #[cfg(windows)]
            if let Some(nr) = &mut self.nr {
                let reset = f.reset || self.reset;
                let adapter = &self.adapter;
                let depth = &self.depth;
                let motion = &self.motion;
                unsafe {
                    own.as_hal_mut::<Vulkan, _, _>(|e| {
                        if let Some(e) = e {
                            nr.record(e.raw_handle(), adapter, depth, motion, render, reset);
                        }
                    });
                }
            }
            Ok((own.finish(), frame as usize, constants))
        }

        /// Windows' frame generation, at the frame's start (renderer.rs,
        /// before the window image is acquired): the frame's token, with
        /// `index` (its packet's) as its value, and the PCL markers up to
        /// the submit's start.
        /// Linux: this frame's token from sl-ngx's presenter
        /// ([`Presenter::token`]), for `evaluate`, or None without one.
        #[cfg(target_os = "linux")]
        pub fn set_frame_token(&mut self, token: Option<usize>) {
            self.frame_token = token;
        }

        /// Every frame while Streamline has Reflex running ([`reflex_ready`]:
        /// the Reflex setting at the start, or frame generation, on or off):
        /// the Reflex mode asked for when it changed ([`apply_reflex`]), the
        /// token and the markers whatever the mode (Reflex guide §4: called
        /// even with Reflex off); the markers name the frame each present
        /// shows, and `evaluate` uses the token.
        ///
        /// Reflex's sleep is not here: this frame's input was read on the
        /// main thread before the frame was handed over, so a sleep here
        /// added to its latency. Streamline's functions are left for the
        /// main thread, which sleeps before it reads the next frame's
        /// input ([`win_reflex_sleep`]); a sleep that failed there is
        /// reported here. Nor, mostly, are the simulation's markers: the
        /// main thread marked them around its own work, from the sleep to
        /// the hand-over ([`win_simulation_end`]), and the submit's start
        /// is marked here alone. A frame it did not mark (the first once
        /// Reflex runs, one whose sleep was not called) has them here, at
        /// the frame's start, before the submit's.
        #[cfg(windows)]
        pub fn fg_begin(&mut self, index: u64) {
            self.fg_win.token = None;
            if let Some(e) = lock(&WIN_SLEEP_FAILED).take() {
                self.fg_failed(&e);
            }
            if !reflex_ready() || !self.on() || self.lost.get() {
                lock(&WIN_SLEEP).fns = None;
                return;
            }
            let lib = self.lib;
            let frame = index as u32;
            let markers: &[u32] = if lock(&WIN_SLEEP).sim.take(frame) {
                &[sl::pcl::RENDER_SUBMIT_START]
            } else {
                &[sl::pcl::SIMULATION_START, sl::pcl::SIMULATION_END, sl::pcl::RENDER_SUBMIT_START]
            };
            // SAFETY: under the lock, for the start that made the viewport;
            // the token is the library's own, kept by it for some frames
            let r = with_started(lib, &self.device, &self.lost, false, |st| unsafe {
                if st.start != self.start {
                    return None;
                }
                // (at least On while frame generation was last asked on,
                // until its present asks it off: DLSS-G guide, Reflex on
                // whenever it runs; a mode refused leaves the frame's
                // token, markers and the main thread's sleep to go on)
                let floor = if self.fg_win.asked != 0 {
                    crate::DlssReflex::On
                } else {
                    crate::DlssReflex::Off
                };
                let reflex = apply_reflex(lib, floor);
                Some((
                    reflex,
                    (|| {
                        let f = lib.latency()?;
                        let mut token: sl::FrameToken = std::ptr::null_mut();
                        sl::check((lib.new_frame_token)(&mut token, &frame)).map_err(|e| format!("slGetNewFrameToken: {e}"))?;
                        for &marker in markers {
                            sl::check((f.pcl_set_marker)(marker, token)).map_err(|e| format!("slPCLSetMarker({marker}): {e}"))?;
                        }
                        Ok::<_, String>((token as usize, f))
                    })(),
                ))
            })
            .flatten();
            match r.as_ref().map(|(reflex, _)| reflex) {
                Some(Err(e)) if !self.fg_win.reflex_refused => {
                    self.fg_win.reflex_refused = true;
                    log::error!("DLSS: {e}");
                }
                Some(Err(_)) | None => {}
                Some(Ok(())) => self.fg_win.reflex_refused = false,
            }
            let mut left = lock(&WIN_SLEEP);
            left.fns = None;
            match r.map(|(_, r)| r) {
                Some(Ok((token, f))) => {
                    self.fg_win.token = Some(token);
                    left.fns = Some(WinFns {
                        token_of: lib.new_frame_token,
                        sleep: f.reflex_sleep,
                        mark: f.pcl_set_marker,
                    });
                    self.fg_win.slept = true;
                }
                Some(Err(e)) => {
                    drop(left);
                    self.fg_failed(&e);
                }
                None => {}
            }
        }

        /// Windows' frame generation, before DLSS's evaluate: the depth and
        /// the motion it reads, copied into frame generation's own
        /// textures, which `fg_present` tags valid until the present.
        /// While Streamline has frame generation loaded (a token from
        /// [`Dlss::fg_begin`]); the copies are made the first time, at the
        /// originals' size and format, and refused, frame generation stays
        /// off for this DLSS.
        #[cfg(windows)]
        fn fg_copy_inputs(&mut self, encoder: &mut wgpu::CommandEncoder) {
            // (a token without frame generation loaded is Reflex's alone)
            if self.fg_win.token.is_none() || !fg_ready() || self.fg_win.inputs_held.is_some() {
                return;
            }
            let (depth, motion) = self.fg_views();
            let (depth, motion) = (depth.texture(), motion.texture());
            let fits =
                |copy: &wgpu::TextureView, of: &wgpu::Texture| copy.texture().size() == of.size() && copy.texture().format() == of.format();
            if !self.fg_win.inputs.as_ref().is_some_and(|[d, m]| fits(d, depth) && fits(m, motion)) {
                // (the last present may still have Streamline read them)
                if let Some(old) = self.fg_win.inputs.take() {
                    super::after_streamline(&self.queue, old);
                }
                if !(depth.usage() & motion.usage()).contains(wgpu::TextureUsages::COPY_SRC) {
                    self.fg_win.inputs_held = Some(crate::dlss_fg::FgHeld::NoCopy);
                    self.fg_failed("the depth or the motion DLSS reads cannot be copied");
                    return;
                }
                let device = &self.device;
                let copy = |of: &wgpu::Texture, label| {
                    device
                        .create_texture(&wgpu::TextureDescriptor {
                            label: Some(label),
                            size: of.size(),
                            mip_level_count: 1,
                            sample_count: 1,
                            dimension: wgpu::TextureDimension::D2,
                            format: of.format(),
                            usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                            view_formats: &[],
                        })
                        .create_view(&Default::default())
                };
                let (made, refused) = crate::gpu_alloc::scoped(device, || [copy(depth, "DLSS FG depth"), copy(motion, "DLSS FG motion")]);
                if refused {
                    self.fg_win.inputs_held = Some(crate::dlss_fg::FgHeld::Memory);
                    log::warn!("DLSS frame generation: the video memory refused its copies of the depth and the motion: off");
                    return;
                }
                self.fg_win.inputs = Some(made);
            }
            if let Some([d, m]) = &self.fg_win.inputs {
                encoder.copy_texture_to_texture(depth.as_image_copy(), d.texture().as_image_copy(), depth.size());
                encoder.copy_texture_to_texture(motion.as_image_copy(), m.texture().as_image_copy(), motion.size());
            }
        }

        /// Windows' frame generation, before the frame's last submit: the
        /// window's image before the interface (`hudless`, at the window's
        /// size, in its format), the interface alone (`ui`, the same, as
        /// dlss_fg.rs `Interface` draws it; None with `AURORA_DLSS_FG_UI=0`)
        /// and the copies of the depth and the motion
        /// ([`Dlss::fg_copy_inputs`]) tagged with the frame's token, and
        /// frame generation asked on for the present, the interface recomposed over them when `ui` is given (guide
        /// §6.6: the scene and the interface interpolated apart, so the
        /// interface does not move with the scene). Off with `hudless` None (the setting off, a modal's blur, a
        /// resize to come), for a frame DLSS did not draw, for a window
        /// under the smallest size it takes, and at a size its status was
        /// not OK at; `keep` keeps the feature's memory through an off of a
        /// moment; `frames` are generated for this one drawn, no more than
        /// the GPU makes. The commands go after the encoder's; None when
        /// there are none to run.
        #[cfg(windows)]
        pub fn fg_present(
            &mut self,
            encoder: &mut wgpu::CommandEncoder,
            hudless: Option<&wgpu::TextureView>,
            ui: Option<&wgpu::TextureView>,
            keep: bool,
            frames: u32,
        ) -> Option<wgpu::CommandBuffer> {
            // (one left by a present whose outcome was not taken)
            self.fg_win.outcome = None;
            let token = self.fg_win.token.filter(|_| fg_ready())?;
            // a frame DLSS drew, its inputs copied: `evaluate` set its
            // constants with the token
            let drew = self.fg_win.inputs.is_some() && self.fg_frame.as_ref().is_some_and(|(t, _)| *t == token);
            let hudless = hudless.filter(|_| drew);
            let size = hudless.map(|view| {
                let size = view.texture().size();
                (size.width, size.height)
            });
            // the GPU's most frames and the smallest size, read before the
            // first ask: more frames than the GPU makes are refused (DLSS-G
            // guide §6.2), a smaller window must have it off (§17)
            if size.is_some() && !self.fg_win.state_read {
                self.fg_win.state_read = true;
                if let Some(state) = self.fg_state() {
                    (self.fg_win.max, self.fg_win.min) = (state.num_frames_to_generate_max, state.min_width_or_height);
                    crate::fg_count::set_most(Some(self.fg_win.max), crate::fg_count::FG_FRAMES_MOST);
                    log::info!(
                        "DLSS frame generation: up to {}x here, windows from {} pixels a side",
                        state.num_frames_to_generate_max + 1,
                        state.min_width_or_height
                    );
                }
            }
            if let (Some(bad), Some(size)) = (self.fg_win.bad, size)
                && bad != size
            {
                (self.fg_win.bad, self.fg_win.retried) = (None, false);
            }
            // (a status of a moment, such as a present Streamline could not
            // make as the window started, must not keep it off at that size
            // until the window is resized: tried once more)
            if self.fg_win.bad.is_some() && super::fg_retry_due(self.fg_win.bad_since, self.fg_win.retried, std::time::Instant::now()) {
                (self.fg_win.bad, self.fg_win.retried) = (None, true);
                log::info!("DLSS frame generation: tried again at this window size");
            }
            let small = size.is_some_and(|(w, h)| w.min(h) < self.fg_win.min);
            self.fg_win.small = small;
            let hudless = hudless.filter(|_| !small && self.fg_win.bad.is_none());
            // (Streamline makes its feature at the first present asked on,
            // each DLSS's own: only with room for it, as Linux's. Asked no
            // more once made; asked off until there is room)
            let hudless = hudless.filter(|view| {
                if self.fg_win.presented == Some(self.viewport) {
                    return true;
                }
                let size = view.texture().size();
                let room = super::fg_room(&self.device);
                let fits = fg_room_for((size.width, size.height), room);
                self.fg_win.making = fits.then_some(room);
                fits
            });
            let mut tagged = match (hudless, &self.fg_win.inputs) {
                (Some(hudless), Some([depth, motion])) => (|| {
                    Some([
                        resource(hudless, &self.adapter, false)?,
                        resource(depth, &self.adapter, false)?,
                        resource(motion, &self.adapter, false)?,
                    ])
                })(),
                _ => None,
            };
            // the interface alone, with the rest only
            let ui = ui.filter(|_| tagged.is_some());
            let mut ui_tagged = ui.and_then(|ui| resource(ui, &self.adapter, false));
            if tagged.is_some()
                && let (Some(hudless), Some([depth, motion])) = (hudless, &self.fg_win.inputs)
            {
                fn read(view: &wgpu::TextureView) -> wgpu::TextureTransition<&wgpu::Texture> {
                    wgpu::TextureTransition {
                        texture: view.texture(),
                        selector: None,
                        state: wgpu::TextureUses::RESOURCE,
                    }
                }
                encoder.transition_resources(
                    std::iter::empty(),
                    [read(hudless), read(depth), read(motion)]
                        .into_iter()
                        .chain(ui.filter(|_| ui_tagged.is_some()).map(read)),
                );
            }
            let on = tagged.is_some();
            let frames = frames.clamp(1, self.fg_win.max.max(1));
            let apart = on && ui_tagged.is_some();
            let mut options = sl::DlssgOptions::new(
                if on { sl::dlssg_mode::ON } else { sl::dlssg_mode::OFF },
                frames,
                if on || keep { sl::DLSSG_RETAIN_RESOURCES_WHEN_OFF } else { 0 },
            );
            if apart {
                options.enable_user_interface_recomposition = sl::TRUE;
            }
            let extent = |(width, height): (u32, u32)| sl::Extent {
                top: 0,
                left: 0,
                width,
                height,
            };
            let (display, render) = (size.map(extent), extent(self.render()));
            let mut own = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("DLSS frame generation inputs"),
            });
            let handle = sl::ViewportHandle::new(self.viewport);
            let lib = self.lib;
            // SAFETY: as in `evaluate`: under the lock, for the start that
            // made the viewport; the token is this frame's ([`fg_begin`]);
            // the structs are locals that outlive the calls; the images are
            // valid until the present (frame generation's own, written by
            // nothing until the next frame's copies, which go after the
            // present), and the Dlss keeps them until its last present
            // (`retire`), the renderer the window's two (dlss_fg.rs
            // `Interface`, through `after_streamline`); no copy is asked,
            // so `own` stays empty
            let r = with_started(lib, &self.device, &self.lost, false, |st| unsafe {
                if st.start != self.start {
                    return None;
                }
                Some(own.as_hal_mut::<Vulkan, _, _>(|e| {
                    let cmd = e.ok_or("not a Vulkan encoder")?.raw_handle();
                    if on && fg_fails() {
                        return Err(String::from("AURORA_DLSS_FG_FAIL"));
                    }
                    let f = lib.dlssg()?;
                    if let (Some([hudless, depth, motion]), Some(display)) = (&mut tagged, display) {
                        let mut tags = vec![
                            sl::ResourceTag::new(hudless, sl::buffer::HUDLESS_COLOR, display).until_present(),
                            sl::ResourceTag::new(depth, sl::buffer::DEPTH, render).until_present(),
                            sl::ResourceTag::new(motion, sl::buffer::MOTION_VECTORS, render).until_present(),
                        ];
                        if let Some(ui) = &mut ui_tagged {
                            tags.push(sl::ResourceTag::new(ui, sl::buffer::UI_COLOR_AND_ALPHA, display).until_present());
                        }
                        sl::check((lib.set_tag_for_frame)(
                            token as sl::FrameToken,
                            &handle,
                            tags.as_ptr(),
                            tags.len() as u32,
                            cmd,
                        ))
                        .map_err(|e| format!("slSetTagForFrame (frame generation): {e}"))?;
                    }
                    sl::check((f.set_options)(&handle, &options)).map_err(|e| format!("slDLSSGSetOptions: {e}"))
                }))
            })
            .flatten();
            match r {
                Some(Ok(())) => {
                    if on && self.fg_win.asked == 0 {
                        log::info!(
                            "DLSS frame generation: on, {} frame(s) generated per frame drawn, {}",
                            frames,
                            if apart {
                                "the interface tagged apart and recomposed"
                            } else if ui.is_some() {
                                "the interface in the scene (its image could not be tagged)"
                            } else {
                                "the interface in the scene (AURORA_DLSS_FG_UI=0)"
                            }
                        );
                    } else if !on && self.fg_win.asked != 0 {
                        log::info!("DLSS frame generation: off for now");
                    }
                    self.fg_win.asked = if on { frames } else { 0 };
                    self.fg_win.used |= on;
                    if !on && !keep {
                        self.fg_win.presented = None;
                    }
                    // (its own inputs are drawn for the next frame,
                    // `fg_inputs`)
                    self.fg_ran = on;
                    if on {
                        self.fg_win.size = size;
                    }
                    Some(own.finish())
                }
                Some(Err(e)) => {
                    self.fg_failed(&e);
                    // (asked off too while it is still on from a frame
                    // before: its state read after the present would count
                    // as a generation, `fg_end`. Once off, a refused off
                    // changes nothing and is no failure)
                    if on || self.fg_win.asked != 0 {
                        self.fg_win.outcome.get_or_insert(Err(e));
                    }
                    if on {
                        // (the room was there: no longer held for it)
                        FG_HELD.store(false, Ordering::Relaxed);
                        // (still on from the frame before, this present
                        // would generate from images not tagged for it)
                        self.fg_off();
                    }
                    None
                }
                None => None,
            }
        }

        /// What this frame's calls for Windows' frame generation gave, once
        /// a frame, after its present ([`Dlss::fg_end`]): the first failure
        /// (asked off, only while it was still on), else Ok where it was
        /// on, None where it was off.
        /// The renderer turns it off after failures in a row
        /// (dlss_fg.rs `GaveUp`); a status other than OK is no failed call
        /// and has its own rule (`bad`).
        #[cfg(windows)]
        pub fn fg_outcome(&mut self) -> Option<Result<(), String>> {
            self.fg_win.outcome.take()
        }

        /// Windows' frame generation asked off now, its memory kept: before
        /// the swapchain is made again outside a present asked off (an
        /// image the window could not give, a hold that did not end), and
        /// for a present that is not the frame's own (DLSS-G guide §17).
        #[cfg(windows)]
        pub fn fg_off(&mut self) {
            if self.fg_win.asked == 0 {
                return;
            }
            match self.fg_set_off(true) {
                Ok(()) => {
                    self.fg_win.asked = 0;
                    log::info!("DLSS frame generation: off for now");
                }
                Err(e) => self.fg_failed(&e),
            }
        }

        /// Windows' frame generation asked off for the viewport, its memory
        /// kept (`keep`) or let go at the next present.
        #[cfg(windows)]
        fn fg_set_off(&self, keep: bool) -> Result<(), String> {
            let options = sl::DlssgOptions::new(sl::dlssg_mode::OFF, 1, if keep { sl::DLSSG_RETAIN_RESOURCES_WHEN_OFF } else { 0 });
            let handle = sl::ViewportHandle::new(self.viewport);
            let lib = self.lib;
            // SAFETY: as in `fg_begin`; `options` lives through the call
            with_started(lib, &self.device, &self.lost, false, |st| unsafe {
                if st.start != self.start {
                    return None;
                }
                Some(
                    lib.dlssg()
                        .and_then(|f| sl::check((f.set_options)(&handle, &options)).map_err(|e| format!("slDLSSGSetOptions: {e}"))),
                )
            })
            .flatten()
            .unwrap_or(Ok(()))
        }

        /// Windows' frame generation's state for the viewport (no options
        /// passed: no VRAM estimate, the cheap call); None when it cannot
        /// be read.
        #[cfg(windows)]
        fn fg_state(&mut self) -> Option<sl::DlssgState> {
            let handle = sl::ViewportHandle::new(self.viewport);
            let lib = self.lib;
            let mut state = sl::DlssgState::new();
            // SAFETY: as in `fg_begin`; `state` lives through the call
            let r = with_started(lib, &self.device, &self.lost, false, |st| unsafe {
                if st.start != self.start {
                    return None;
                }
                Some(lib.dlssg().and_then(|f| {
                    sl::check((f.get_state)(&handle, &mut state, std::ptr::null())).map_err(|e| format!("slDLSSGGetState: {e}"))
                }))
            })
            .flatten();
            match r {
                Some(Ok(())) => Some(state),
                Some(Err(e)) => {
                    self.fg_failed(&e);
                    self.fg_win.outcome.get_or_insert(Err(e));
                    None
                }
                None => None,
            }
        }

        /// Windows' frame generation for Preferences: Streamline's status
        /// when it turned it off at this window size, or why the viewer
        /// asks it off (its copies not had, a window too small, no room in
        /// the video memory).
        #[cfg(windows)]
        pub fn fg_shown(&self) -> crate::dlss_fg::FgShown {
            use crate::dlss_fg::{FgHeld, FgShown};
            let refused = self.fg_win.bad.filter(|b| Some(*b) == self.fg_win.size).and(self.fg_win.status);
            if let Some(status) = refused {
                return FgShown::Streamline(Some(sl::dlssg_status(status)));
            }
            if let Some(held) = &self.fg_win.inputs_held {
                return FgShown::StreamlineHeld(held.clone());
            }
            if self.fg_win.small {
                return FgShown::StreamlineHeld(FgHeld::Small(self.fg_win.min));
            }
            if fg_held_for_memory() {
                return FgShown::HeldForMemory;
            }
            FgShown::Streamline(None)
        }

        /// Windows' frame generation's running totals of frames presented
        /// and of frames drawn, while it was asked on.
        #[cfg(windows)]
        pub fn fg_totals(&self) -> (u64, u64) {
            (self.fg_win.presented_total, self.fg_win.drawn_total)
        }

        /// Windows' frame generation: the frame's commands are submitted
        /// (its PCL marker).
        #[cfg(windows)]
        pub fn fg_submitted(&mut self) {
            self.fg_mark(sl::pcl::RENDER_SUBMIT_END);
        }

        /// Windows' frame generation: the window's image is about to be
        /// presented (its PCL marker).
        #[cfg(windows)]
        /// The present's start marker. The first present with frame
        /// generation asked on a feature is counted as the render thread's
        /// setup until the guard returned drops after the present:
        /// Streamline makes frame generation's feature in it, seconds on a
        /// cold NGX cache (as its Linux counterpart, `Dlss::generate`).
        /// `scene`: the present carries a frame drawn with DLSS. Only such
        /// a present spends the first present: one without (frame
        /// generation being turned off, which failed) is counted too but
        /// leaves the next with a frame counted. That one is counted once
        /// per feature, so a run of them (video memory full, turning it
        /// off failing each time) does not count every present.
        #[must_use = "the setup ends when this is dropped, after the present"]
        pub fn fg_presenting(&mut self, scene: bool) -> Option<crate::setup_work::Guard> {
            self.fg_mark(sl::pcl::PRESENT_START);
            if self.fg_win.asked == 0 || self.fg_win.presented == Some(self.viewport) {
                return None;
            }
            if scene {
                self.fg_win.presented = Some(self.viewport);
            } else if self.fg_win.presented_bare == Some(self.viewport) {
                return None;
            } else {
                self.fg_win.presented_bare = Some(self.viewport);
            }
            Some(crate::setup_work::begin("DLSS frame generation's first present"))
        }

        /// Windows' frame generation was asked on for the last present: a
        /// swapchain made again now would be made under it, which the
        /// DLSS-G guide (§17) says to avoid (off for a present first).
        #[cfg(windows)]
        pub fn fg_asked(&self) -> bool {
            self.fg_win.asked != 0
        }

        /// Windows' frame generation: the PCL marker `marker` (a stage of
        /// the submit or the present, `sl::pcl`) for the frame's token.
        #[cfg(windows)]
        fn fg_mark(&mut self, marker: u32) {
            let Some(token) = self.fg_win.token else {
                return;
            };
            let lib = self.lib;
            // SAFETY: as in `fg_begin`
            let r = with_started(lib, &self.device, &self.lost, false, |st| unsafe {
                if st.start != self.start {
                    return None;
                }
                Some(lib.latency().and_then(|f| {
                    sl::check((f.pcl_set_marker)(marker, token as sl::FrameToken)).map_err(|e| format!("slPCLSetMarker({marker}): {e}"))
                }))
            })
            .flatten();
            if let Some(Err(e)) = r {
                self.fg_failed(&e);
            }
        }

        /// Windows' frame generation, once the window's image is presented:
        /// the present's end marker, and the frame's token let go. With
        /// frame generation asked, its state, logged at the first present,
        /// each 600th and when its status changes; a status other than OK
        /// asks it off at this window size (`bad`).
        #[cfg(windows)]
        pub fn fg_end(&mut self) {
            self.fg_mark(sl::pcl::PRESENT_END);
            self.fg_win.token = None;
            if self.fg_win.asked == 0 {
                return;
            }
            self.fg_win.presents += 1;
            // (the present that made its feature: the next reading of the
            // video memory must begin after it, `fg_allocated`)
            if self.fg_win.presented == Some(self.viewport)
                && let Some(room) = self.fg_win.making.take()
            {
                super::fg_allocated();
                fg_made_again(room);
            }
            let Some(state) = self.fg_state() else {
                return;
            };
            self.fg_win.outcome.get_or_insert(Ok(()));
            (self.fg_win.max, self.fg_win.min) = (state.num_frames_to_generate_max, state.min_width_or_height);
            crate::fg_count::set_most(Some(self.fg_win.max), crate::fg_count::FG_FRAMES_MOST);
            self.fg_win.presented_total += u64::from(state.num_frames_actually_presented);
            self.fg_win.drawn_total += 1;
            let n = self.fg_win.presents;
            if n == 1 || n.is_multiple_of(600) || self.fg_win.status != Some(state.status) {
                let level = if state.status == 0 { log::Level::Info } else { log::Level::Warn };
                log::log!(
                    level,
                    "DLSS frame generation: {n} presents, status {}; {} frame(s) presented per frame drawn, up to {}x here (minimum size {})",
                    sl::dlssg_status(state.status),
                    state.num_frames_actually_presented,
                    state.num_frames_to_generate_max + 1,
                    state.min_width_or_height,
                );
            }
            self.fg_win.status = Some(state.status);
            // (DLSS-G guide §14.3: "If not, disable DLSS-G"; three presents
            // in a row, so one of a moment, as Reflex starts, does not keep
            // it off). Asked off by the next frame's `fg_present`, not here:
            // options set again after the present fall on the frame already
            // presented (Streamline: "Repeated slDLSSGSetOptions() call")
            (self.fg_win.bad_run, self.fg_win.ok_run) = if state.status == 0 {
                (0, self.fg_win.ok_run.saturating_add(1))
            } else {
                (self.fg_win.bad_run + 1, 0)
            };
            if self.fg_win.ok_run >= super::FG_OK_RUN {
                self.fg_win.retried = false;
            }
            if self.fg_win.bad_run >= 3 {
                if self.fg_win.retried {
                    log::warn!("DLSS frame generation: off at this window size, on again at another");
                } else {
                    log::warn!(
                        "DLSS frame generation: off at this window size, tried again in {} s or at another size",
                        super::FG_RETRY.as_secs()
                    );
                }
                (self.fg_win.bad, self.fg_win.bad_run) = (self.fg_win.size, 0);
                self.fg_win.bad_since = Some(std::time::Instant::now());
            }
        }

        /// Windows' frame generation failed: one line in the log a DLSS.
        #[cfg(windows)]
        fn fg_failed(&mut self, e: &str) {
            if !self.fg_win.failed {
                self.fg_win.failed = true;
                log::error!("DLSS frame generation: {e}");
            }
        }

        /// Frame generation's own depth and motion ([`FgIn`]), into
        /// `encoder` beside the inputs' pass, on a frame after one frame
        /// generation ran on: with it off (the setting, a modal's blur),
        /// nothing is drawn, and its textures go after a while.
        fn fg_inputs(&mut self, encoder: &mut wgpu::CommandEncoder) {
            let runs = std::mem::take(&mut self.fg_ran);
            let Some(fg) = &mut self.fg_in else { return };
            fg.drawn = false;
            if !runs {
                fg.idle = fg.idle.saturating_add(1);
                if fg.idle >= FG_IN_IDLE
                    && let Some(own) = fg.own.take()
                {
                    // (the last frame generation read them through
                    // Streamline, which wgpu does not see)
                    self.queue.on_submitted_work_done(move || drop(own));
                }
                return;
            }
            fg.idle = 0;
            if fg.refused {
                return;
            }
            if fg.own.is_none() {
                let size = self.motion.texture().size();
                let device = &self.device;
                let make = |label, format, usage| {
                    device
                        .create_texture(&wgpu::TextureDescriptor {
                            label: Some(label),
                            size,
                            mip_level_count: 1,
                            sample_count: 1,
                            dimension: wgpu::TextureDimension::D2,
                            format,
                            usage,
                            view_formats: &[],
                        })
                        .create_view(&Default::default())
                };
                // (read by Streamline as the feature's are; Windows copies
                // them in turn, `fg_copy_inputs`)
                let read = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC;
                let (made, refused) = crate::gpu_alloc::scoped(device, || {
                    (
                        make("DLSS FG depth of its own", self.depth.texture().format(), read),
                        make("DLSS FG motion of its own", MOTION_FORMAT, self.motion.texture().usage() | read),
                    )
                });
                if refused {
                    fg.refused = true;
                    log::warn!("DLSS frame generation: the video memory refused its own depth and motion: it reads DLSS's");
                    return;
                }
                fg.own = Some(made);
                super::fg_allocated();
            }
            let Some((depth, motion)) = &fg.own else { return };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("DLSS FG inputs"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: motion,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&fg.pipeline);
            pass.set_bind_group(0, &fg.group, &[]);
            pass.draw(0..3, 0..1);
            drop(pass);
            fg.drawn = true;
        }

        /// The depth and the motion frame generation reads this frame: its
        /// own where they were drawn ([`FgIn`]), else the feature's.
        fn fg_views(&self) -> (wgpu::TextureView, wgpu::TextureView) {
            match &self.fg_in {
                Some(FgIn {
                    own: Some((depth, motion)),
                    drawn: true,
                    ..
                }) => (depth.clone(), motion.clone()),
                _ => (self.depth.clone(), self.motion.clone()),
            }
        }

        /// Frame generation (prototype, `RenderSettings::dlss_fg`, Linux's sl-ngx
        /// only): the frame halfway between the last frame and this one,
        /// without the interface, written to `out`. `hudless` is this frame
        /// before the interface was drawn; depth and motion are the ones
        /// this frame's DLSS evaluate tagged. Both images at the display
        /// size, in one format. The frame as shown is not handed to NGX: its
        /// interface, taken from where the two differ, smeared the dock
        /// and chat bar at some window sizes (1226x2055, not 1226x2050), so
        /// the caller lays the real frame's interface over `out`
        /// (`dlss_fg::FrameGen::present_into`). `reset` starts the history
        /// afresh (a frame went by without generation). The commands go
        /// after the encoder's; the flag says whether `out` holds a
        /// generated frame (not after a reset: there is no frame before).
        /// None when nothing ran: NGX would have made the feature with too
        /// little video memory free, or before a reading of it counted
        /// what this frame made ([`fg_room_for`]); the frame as drawn is
        /// shown alone.
        ///
        /// Frame generation runs on a viewport of its own ([`Started::fg`]),
        /// not this DLSS's, so a DLSS made again at the same size keeps
        /// its feature: NGX made it again with each DLSS before, and its
        /// creation with the video memory full crashed in NVIDIA's library
        /// (a photo's tiles refused, then the render targets made again).
        /// Where it must be made again, the gate decides. The depth and
        /// motion are tagged with the evaluate for that.
        ///
        /// `nth`: which generated frame of how many for this frame drawn,
        /// from 1 on: (1, 1) is the one halfway, (1, 3) a quarter of the
        /// way from the last frame. Called for each in turn, with the same images
        /// but `out`, which may be the same one once it was read. The first
        /// after a reset, or of a new feature, makes no frame and is told to
        /// NGX as one of one: none of the others is asked for then.
        pub fn generate(
            &mut self,
            encoder: &mut wgpu::CommandEncoder,
            hudless: &wgpu::TextureView,
            out: &wgpu::TextureView,
            reset: bool,
            nth: (u32, u32),
        ) -> Result<Option<(wgpu::CommandBuffer, bool)>, super::FgFailed> {
            // (kept for the frame's next one)
            let frame = if nth.0 < nth.1 { self.fg_frame } else { self.fg_frame.take() };
            let (token, mut constants) = frame.ok_or("no DLSS evaluate this frame")?;
            if !self.on() || self.lost.get() {
                return Err("DLSS is off".into());
            }
            let lost = "a texture is not Vulkan's";
            let mut hudless_r = resource(hudless, &self.adapter, false).ok_or(lost)?;
            let mut out_r = resource(out, &self.adapter, true).ok_or(lost)?;
            let read = |view: &wgpu::TextureView| -> wgpu::TextureTransition<wgpu::Texture> {
                wgpu::TextureTransition {
                    texture: view.texture().clone(),
                    selector: None,
                    state: wgpu::TextureUses::RESOURCE,
                }
            };
            // the depth and motion: frame generation's own where this frame
            // drew them (`FgIn`), else the ones this frame's DLSS evaluate
            // read (tagged on its viewport, not frame generation's)
            let (fg_depth, fg_motion) = self.fg_views();
            let mut depth_r = resource(&fg_depth, &self.adapter, false).ok_or(lost)?;
            let mut motion_r = resource(&fg_motion, &self.adapter, false).ok_or(lost)?;
            let transitions = [
                read(hudless),
                read(&fg_depth),
                read(&fg_motion),
                wgpu::TextureTransition {
                    texture: out.texture().clone(),
                    selector: None,
                    state: wgpu::TextureUses::STORAGE_READ_WRITE,
                },
            ];
            encoder.transition_resources(
                std::iter::empty(),
                transitions.iter().map(|t| wgpu::TextureTransition {
                    texture: &t.texture,
                    selector: None,
                    state: t.state,
                }),
            );
            let mut own = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("DLSS frame generation"),
            });
            let reset = reset || constants.reset == sl::TRUE;
            constants.reset = sl::boolean(reset);
            let size = hudless.texture().size();
            let extent = sl::Extent {
                top: 0,
                left: 0,
                width: size.width,
                height: size.height,
            };
            let msize = fg_motion.texture().size();
            let render = sl::Extent {
                top: 0,
                left: 0,
                width: msize.width,
                height: msize.height,
            };
            let shape = FgShape {
                size: (size.width, size.height),
                format: hudless.texture().format(),
                render: (msize.width, msize.height),
            };
            let lib = self.lib;
            /// What the evaluate under the lock came to.
            enum Fg {
                Ran {
                    made: bool,
                },
                /// not made for want of video memory, or not yet (a
                /// reading of it awaited), with the viewport that may
                /// still hold a feature of another shape, taken from the
                /// start to be freed, and why for the log
                Held(Option<FgViewport>, &'static str),
            }
            // SAFETY: as in `evaluate`: under the lock, for the start that
            // made the DLSS; the token is this frame's, from `evaluate`,
            // whose frame record the library keeps for some frames; the
            // structs are locals that outlive the calls
            let r = with_started(lib, &self.device, &self.lost, false, |st| unsafe {
                if st.start != self.start {
                    return None;
                }
                let fg = st.fg.get_or_insert_with(|| FgViewport {
                    id: VIEWPORTS.fetch_add(1, Ordering::Relaxed),
                    made: None,
                    live: false,
                });
                FG_VIEWPORT.store(true, Ordering::Relaxed);
                // (sl-ngx makes the feature at this evaluate)
                let making = fg.made != Some(shape);
                // (read here, on the render thread: what this frame made
                // before it counts)
                let room = if making {
                    super::fg_room(&self.device)
                } else {
                    super::FgRoom::Unknown
                };
                if making && !fg_room_for(shape.size, room) {
                    // the feature of another shape freed, not kept while
                    // this one waits: it takes the room this one needs,
                    // and sl-ngx frees it only at an evaluate. The next
                    // frame makes another viewport
                    let old = if fg.live { st.fg.take() } else { None };
                    if old.is_some() {
                        FG_VIEWPORT.store(false, Ordering::Relaxed);
                    }
                    let why = if room == super::FgRoom::Waiting {
                        "of another size, replaced"
                    } else {
                        "held for video memory"
                    };
                    // (no evaluate this frame: not running, the window
                    // frame's flag set before the gate answered)
                    crate::dlss_fg::set_running(false);
                    return Some(Ok(Fg::Held(old, why)));
                }
                fg.live = true;
                // (a new feature has no frame before: a reset; and the
                // crash reports count it running from here, a hold lifted
                // or not: the window frame said "held" before this
                // evaluate, and NVIDIA's library crashed making it)
                if making {
                    constants.reset = sl::TRUE;
                    crate::dlss_fg::set_running(true);
                }
                let handle = sl::ViewportHandle::new(fg.id);
                // counted from inside the lock (a wait on it is no setup
                // of this thread's)
                let _setup = making.then(|| crate::setup_work::begin("DLSS frame generation's first frame"));
                // (the evaluate's `sl::Result` kept beside the message:
                // `fg_made_after` reads it; `None` for a failure before it)
                let ran = own.as_hal_mut::<Vulkan, _, _>(|e| -> Result<(), (Option<i32>, String)> {
                    let cmd = e.ok_or((None, String::from("not a Vulkan encoder")))?.raw_handle();
                    // (past the gate: a frame held for video memory is no
                    // generation; before NGX, whose feature stays as it was)
                    if fg_fails() {
                        return Err((None, String::from("AURORA_DLSS_FG_FAIL")));
                    }
                    let token = token as sl::FrameToken;
                    sl::check((lib.set_constants)(&constants, token, &handle)).map_err(|e| (None, format!("slSetConstants: {e}")))?;
                    let tags = [
                        sl::ResourceTag::new(&mut hudless_r, sl::buffer::HUDLESS_COLOR, extent),
                        sl::ResourceTag::new(&mut out_r, sl::buffer::SCALING_OUTPUT_COLOR, extent),
                        sl::ResourceTag::new(&mut depth_r, sl::buffer::DEPTH, render),
                        sl::ResourceTag::new(&mut motion_r, sl::buffer::MOTION_VECTORS, render),
                    ];
                    let mut inputs = vec![(&raw const handle).cast::<sl::Base>()];
                    inputs.extend(tags.iter().map(|tag| (&raw const *tag).cast::<sl::Base>()));
                    // (an sl-ngx without it makes the only one, which is
                    // all that is asked of it: fg_count.rs)
                    #[cfg(target_os = "linux")]
                    let (index, count) = if constants.reset == sl::TRUE { (1, 1) } else { nth };
                    #[cfg(target_os = "linux")]
                    if count > 1 {
                        let set = multi_fns(lib).ok_or((None, String::from("this sl-ngx makes one frame")))?;
                        let r = (set.set_generated)(fg.id, index, count);
                        if r != vk::Result::SUCCESS {
                            return Err((None, format!("slngxSetGeneratedFrame {index} of {count}: {r}")));
                        }
                    }
                    let code = (lib.evaluate)(sl::FEATURE_DLSS_G, token, inputs.as_ptr(), inputs.len() as u32, cmd);
                    sl::check(code).map_err(|e| (Some(code), format!("slEvaluateFeature (frame generation): {e}")))
                });
                // (what sl-ngx holds after it, from its code: a feature
                // NGX made and refused the frame of is kept, and the next
                // evaluate takes it with a reset; one NGX did not make is
                // made at the next evaluate, through the gate, whatever its
                // shape: a failed creation, or a new device's first)
                let code = match &ran {
                    Ok(()) => Some(sl::OK),
                    Err((code, _)) => *code,
                };
                fg.made = super::fg_made_after(code, shape, fg.made);
                if making {
                    if fg.made == Some(shape) {
                        fg_made_again(room);
                    } else {
                        // (the room was there: no longer held for it,
                        // whatever failed)
                        FG_HELD.store(false, Ordering::Relaxed);
                    }
                }
                Some(ran.map(|()| Fg::Ran { made: making }).map_err(|(_, e)| e))
            })
            .flatten()
            .ok_or("DLSS is no longer started for this feature")?;
            let made = match r {
                Ok(Fg::Ran { made }) => made,
                Ok(Fg::Held(old, why)) => {
                    if let Some(old) = old {
                        fg_free_after(&self.queue, lib, self.start, self.lost.clone(), old, why);
                    }
                    return Ok(None);
                }
                // (submitted all the same: making the feature records into
                // them, sl-ngx's README)
                Err(error) => {
                    return Err(super::FgFailed {
                        error,
                        commands: Some(own.finish()),
                    });
                }
            };
            // (its own inputs are drawn for the next frame, `fg_inputs`)
            self.fg_ran = true;
            Ok(Some((own.finish(), !reset && !made)))
        }

        /// Gives the feature back to Streamline once the frames submitted with it
        /// are done, without waiting for them here: a resize makes a
        /// feature per size, and waiting for the device at each stalled the
        /// frame. The callback runs where the device is polled, under
        /// Streamline's lock, and keeps the textures the feature read and wrote.
        /// A lost device's feature stays with its start of Streamline ([`release`],
        /// [`abandon`]).
        fn retire(&self) {
            if !self.made {
                return;
            }
            // Windows' frame generation asked off, without its memory kept,
            // before its feature is freed (DLSS-G guide §6.4: off, then
            // `slFreeResources`): the frames after this one have no DLSS
            // to ask it off
            #[cfg(windows)]
            if self.fg_win.used
                && let Err(e) = self.fg_set_off(false)
            {
                log::error!("DLSS frame generation: off as the feature goes: {e}");
            }
            // (and the main thread sleeps no more for it: with DLSS off, or
            // the renderer gone, no `fg_begin` would take its functions
            // back; a sleep under way is waited for by `shut_down`)
            #[cfg(windows)]
            if self.fg_win.slept {
                lock(&WIN_SLEEP).fns = None;
            }
            let (lib, lost, start, viewport) = (self.lib, self.lost.clone(), self.start, self.viewport);
            // (the guides and the exposure too: the feature reads them until
            // its last evaluate has run; and frame generation's copies,
            // until its last present)
            let guides = self
                .rr
                .as_ref()
                .map(|rr| (rr.diffuse.clone(), rr.specular.clone(), rr.normals.clone()));
            let exposure = self.exposure.as_ref().map(|(view, _)| view.clone());
            #[cfg(windows)]
            let fg_inputs = self.fg_win.inputs.clone();
            #[cfg(not(windows))]
            let fg_inputs: Option<()> = None;
            let held = (
                self.color.clone(),
                self.safe.clone(),
                self.depth.clone(),
                self.motion.clone(),
                self.output.clone(),
                guides,
                exposure,
                fg_inputs,
                self.fg_in.as_ref().and_then(|fg| fg.own.clone()),
            );
            let begun = std::time::Instant::now();
            // (frame generation's copies: an empty submission first, which
            // is behind the last present's work, `after_streamline`)
            #[cfg(windows)]
            if self.fg_win.used {
                self.queue.submit(std::iter::empty());
            }
            self.queue.on_submitted_work_done(move || {
                release(lib, &lost, start, viewport);
                drop(held);
                log::info!(
                    "DLSS: feature released {:.1} ms after it was retired, nothing waited",
                    begun.elapsed().as_secs_f64() * 1000.0
                );
            });
        }
    }

    impl Drop for Dlss {
        fn drop(&mut self) {
            self.retire();
        }
    }

    #[cfg(test)]
    mod tests {
        use super::shape;
        use crate::{DlssModel, DlssRrModel};

        #[test]
        fn a_ray_reconstruction_model_leaves_super_resolution_as_it_is() {
            let sr = |rr_model| shape((960, 540), (1920, 1080), (DlssModel::default(), rr_model), false);
            assert!(sr(DlssRrModel::D) == sr(DlssRrModel::E));
            assert!(sr(DlssRrModel::Default) == sr(DlssRrModel::F));
            // Ray Reconstruction itself is made again for its new model,
            // unless a debug preset overrides both
            if std::env::var_os("AURORA_DLSS_RR_PRESET").is_none() {
                let rr = |rr_model| shape((960, 540), (1920, 1080), (DlssModel::default(), rr_model), true);
                assert!(rr(DlssRrModel::D) != rr(DlssRrModel::E));
            }
        }

        #[test]
        fn a_super_resolution_model_leaves_ray_reconstruction_as_it_is() {
            let rr = |model| shape((960, 540), (1920, 1080), (model, DlssRrModel::default()), true);
            assert!(rr(DlssModel::K) == rr(DlssModel::L));
            assert!(rr(DlssModel::Default) == rr(DlssModel::M));
            // super resolution itself is made again for its new model,
            // unless a debug preset overrides both
            if std::env::var_os("AURORA_DLSS_PRESET").is_none() {
                let sr = |model| shape((960, 540), (1920, 1080), (model, DlssRrModel::default()), false);
                assert!(sr(DlssModel::K) != sr(DlssModel::L));
            }
        }
    }
}

#[cfg(not(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64")))))]
mod imp {
    use super::{Frame, Inputs};

    pub(crate) fn fg_wanted(_: bool) -> bool {
        false
    }

    pub(crate) fn fg_let_go(_: &wgpu::Device, _: &wgpu::Queue, _: &'static str) -> bool {
        true
    }

    pub(crate) fn fg_dropped() -> bool {
        false
    }

    pub(crate) fn fg_held_for_memory() -> bool {
        false
    }

    pub(crate) fn fg_waiting_for_memory() -> bool {
        false
    }

    pub(crate) fn fg_ready() -> bool {
        false
    }

    pub(crate) fn fg_unavailable() -> Option<crate::DlssFgUnavailable> {
        None
    }

    pub(crate) fn set_fg_at_start(_: bool) {}

    pub(crate) fn fg_restart(_: bool) -> bool {
        false
    }

    pub(crate) fn reflex_wanted(_: crate::DlssReflex) -> crate::DlssReflex {
        crate::DlssReflex::Off
    }

    pub(crate) fn set_reflex(_: crate::DlssReflex) {}

    pub(crate) fn set_reflex_at_start(_: crate::DlssReflex) {}

    pub(crate) fn reflex_restart(_: crate::DlssReflex) -> bool {
        false
    }

    #[cfg(windows)]
    pub(crate) fn reflex_rest(_: &wgpu::Device, _: &crate::device_lost::DeviceLost) {}

    pub(crate) fn reflex_ready() -> bool {
        false
    }

    pub(crate) fn hooks_swapchains() -> bool {
        false
    }

    pub(crate) fn wanted(_: bool) -> bool {
        false
    }

    pub(crate) fn nr_set_config(_: crate::DlssNrConfig) {}

    pub(crate) fn nr_status() -> crate::DlssNrStatus {
        crate::DlssNrStatus::Unavailable
    }

    pub(crate) fn nr_retry() {}

    pub(crate) fn nr_wanted(_: bool) -> bool {
        false
    }

    pub(crate) fn support() -> crate::DlssSupport {
        crate::DlssSupport::NotBuilt
    }

    pub(crate) fn support_on(_: &wgpu::Device) -> crate::DlssSupport {
        crate::DlssSupport::NotBuilt
    }

    pub(crate) fn retry() {}

    pub(crate) fn rr_retry() {}

    pub(crate) fn retry_asked(_: &mut u64) -> bool {
        false
    }

    pub(crate) fn refused_here() -> bool {
        false
    }

    pub(crate) fn refused_memory(_: &str, _: bool) {}

    pub(crate) fn closing(_: &wgpu::Device) {}

    pub(crate) fn left_behind() {}

    #[cfg(windows)]
    pub(crate) fn xr_entry() -> Option<ash::Entry> {
        None
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(crate) fn xr_instance_extensions(_: &ash::Entry) -> Option<Vec<&'static std::ffi::CStr>> {
        None
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(crate) fn xr_device_extensions(_: &wgpu::hal::vulkan::Adapter) -> Option<Vec<&'static std::ffi::CStr>> {
        None
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(crate) fn opening_device(_: bool) -> bool {
        true
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(crate) fn opened_for_xr(_: &wgpu::Adapter, _: &wgpu::Device, _: bool) {}

    pub(crate) fn folder_named() -> Option<String> {
        None
    }

    pub(crate) fn default_folder() -> Option<String> {
        None
    }

    pub(crate) fn instance(_: &wgpu::InstanceDescriptor) -> Option<wgpu::Instance> {
        None
    }

    #[cfg(windows)]
    pub(crate) fn forget_instance() {}

    #[cfg(windows)]
    pub(crate) fn fg_ever_loaded() -> bool {
        false
    }

    #[cfg(windows)]
    pub(crate) fn swapchains_past_streamline(_: &wgpu::Instance, _: &wgpu::Surface<'_>) -> Result<bool, String> {
        Ok(false)
    }

    pub(crate) fn request_device(
        _: &wgpu::Adapter,
        _: &wgpu::DeviceDescriptor,
        _: wgpu::Limits,
        _: &crate::gpu_diagnostics::vulkan::Plan,
    ) -> Option<(wgpu::Device, wgpu::Queue)> {
        None
    }

    pub(crate) fn optimal_size(_: &wgpu::Device, _: &crate::device_lost::DeviceLost, _: (u32, u32), _: f32, _: bool) -> Option<(u32, u32)> {
        None
    }

    pub(crate) fn rr_device() -> bool {
        false
    }

    pub(crate) fn rr_ready() -> bool {
        false
    }

    pub(crate) fn rr_ready_on(_: &wgpu::Device) -> bool {
        false
    }

    pub(crate) fn rr_refused_here() -> bool {
        false
    }

    pub(crate) fn rr_probe(_: &wgpu::Device, _: &crate::device_lost::DeviceLost) {}

    pub(crate) fn snapshot_rr_refused() -> bool {
        false
    }

    pub(crate) fn snapshot_rr_refused_here() -> bool {
        false
    }

    pub(crate) fn rr_targets_refused(_: bool) {}

    pub(crate) fn snapshot_rr_targets_refused() {}

    pub(crate) fn snapshot_rr_waits() -> bool {
        false
    }

    pub(crate) fn snapshot_begins(_: Option<(i64, std::time::Instant)>, _: u64, _: bool) {}

    pub(crate) fn snapshot_draws(_: super::Drawing) {}

    pub(crate) fn snapshot_ends() {}

    pub(crate) fn rr_wanted(_: bool) -> bool {
        false
    }

    pub(crate) fn resizing(_: (u32, u32), _: &std::cell::Cell<Option<(u32, u32)>>) -> Option<std::time::Instant> {
        None
    }

    /// Never made without the feature.
    pub(crate) struct Dlss(std::convert::Infallible);

    impl Dlss {
        pub fn new(
            _: &wgpu::Device,
            _: &wgpu::Queue,
            _: &crate::device_lost::DeviceLost,
            _: (u32, u32),
            _: (u32, u32),
            _: (crate::DlssModel, crate::DlssRrModel),
            _: &Inputs,
            _: bool,
            _: bool,
        ) -> Option<Self> {
            None
        }

        pub fn output(&self) -> &wgpu::TextureView {
            match self.0 {}
        }

        pub fn fits(&self, _: &wgpu::Device, _: (u32, u32), _: (u32, u32), _: (crate::DlssModel, crate::DlssRrModel), _: &Inputs) -> bool {
            match self.0 {}
        }

        pub fn remodel(&mut self, _: (crate::DlssModel, crate::DlssRrModel)) {
            match self.0 {}
        }

        pub fn rebind(&mut self, _: &Inputs) {
            match self.0 {}
        }

        pub fn bytes(&self) -> u64 {
            match self.0 {}
        }

        pub fn on(&self) -> bool {
            match self.0 {}
        }

        pub fn dlaa(&self) -> bool {
            match self.0 {}
        }

        pub fn failed(&self) -> bool {
            match self.0 {}
        }

        pub fn serving(&mut self, _: bool, _: bool) {
            match self.0 {}
        }

        pub fn snapshot(&self) -> bool {
            match self.0 {}
        }

        pub fn rr_on(&self) -> bool {
            match self.0 {}
        }

        pub fn encode(&mut self, _: &wgpu::Queue, _: &mut wgpu::CommandEncoder, _: &Frame) -> Option<wgpu::CommandBuffer> {
            match self.0 {}
        }

        pub fn encode_alpha(&self, _: &mut wgpu::CommandEncoder) {
            match self.0 {}
        }

        pub fn generate(
            &mut self,
            _: &mut wgpu::CommandEncoder,
            _: &wgpu::TextureView,
            _: &wgpu::TextureView,
            _: bool,
            _: (u32, u32),
        ) -> Result<Option<(wgpu::CommandBuffer, bool)>, super::FgFailed> {
            match self.0 {}
        }

        #[cfg(windows)]
        pub fn fg_begin(&mut self, _: u64) {
            match self.0 {}
        }

        #[cfg(windows)]
        pub fn fg_present(
            &mut self,
            _: &mut wgpu::CommandEncoder,
            _: Option<&wgpu::TextureView>,
            _: Option<&wgpu::TextureView>,
            _: bool,
            _: u32,
        ) -> Option<wgpu::CommandBuffer> {
            match self.0 {}
        }

        #[cfg(windows)]
        pub fn fg_submitted(&mut self) {
            match self.0 {}
        }

        #[cfg(windows)]
        pub fn fg_presenting(&mut self, _scene: bool) -> Option<crate::setup_work::Guard> {
            match self.0 {}
        }

        #[cfg(windows)]
        pub fn fg_asked(&self) -> bool {
            match self.0 {}
        }

        #[cfg(windows)]
        pub fn fg_off(&mut self) {
            match self.0 {}
        }

        #[cfg(windows)]
        pub fn fg_end(&mut self) {
            match self.0 {}
        }

        #[cfg(windows)]
        pub fn fg_outcome(&mut self) -> Option<Result<(), String>> {
            match self.0 {}
        }

        #[cfg(windows)]
        pub fn fg_shown(&self) -> crate::dlss_fg::FgShown {
            match self.0 {}
        }

        #[cfg(windows)]
        pub fn fg_totals(&self) -> (u64, u64) {
            match self.0 {}
        }
    }
}

/// Windows: `held` (frame generation's images) let go once Streamline is
/// through with them. It reads them at the present, on its own queue,
/// which wgpu does not track; its queue parallelism mode 0
/// (eBlockPresentingClientQueue, `DlssgOptions`) holds the presenting
/// queue, the viewer's only one, until that work ends. So an empty
/// submission made now, after the present that last named them, finishes
/// after it, and they go then, where the device is polled. Called only
/// after that present.
#[cfg(windows)]
pub(crate) fn after_streamline<T: Send + 'static>(queue: &wgpu::Queue, held: T) {
    queue.submit(std::iter::empty());
    queue.on_submitted_work_done(move || drop(held));
}

/// The main thread's last reading of the video memory, for frame
/// generation's gate: when the driver query that gave it began, its budget
/// and usage, and the bytes wgpu had allocated as that query ran, read by
/// the sampling thread around it (vram.rs `baseline`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FgReading {
    began: std::time::Instant,
    budget: u64,
    usage: u64,
    then: u64,
}

/// What the main thread last published for the gate ([`fg_memory`]).
#[derive(Clone, Copy, Debug)]
struct FgMemory {
    /// the last reading; None without one
    reading: Option<FgReading>,
    /// since when there has been no reading: the sampler's first query,
    /// begun with the device, has not answered yet. None once a reading
    /// came, and in a build that sends none
    no_reading_since: Option<std::time::Instant>,
}

impl FgMemory {
    /// Nothing published yet.
    const NONE: Self = Self {
        reading: None,
        no_reading_since: None,
    };

    /// The reading of a frame at `now`, or none: waited for from the first
    /// frame without one, never moved by what is made, so a sampler that
    /// never answers holds frame generation only that long.
    fn publish(&mut self, reading: Option<FgReading>, now: std::time::Instant) {
        self.no_reading_since = match reading {
            None => self.no_reading_since.or(Some(now)),
            Some(_) => None,
        };
        self.reading = reading;
    }
}

/// The reading and its wait under one lock: the render thread never sees
/// the wait ended without the reading that ended it, which would be no
/// reading to wait for ([`FgRoom::Unknown`]).
static FG_MEMORY: std::sync::Mutex<FgMemory> = std::sync::Mutex::new(FgMemory::NONE);

/// When render targets, a DLSS feature or frame generation's images were
/// last made ([`fg_allocated`]): the driver's usage counts them only from
/// a query begun after, and NGX's features are not in wgpu's counters.
static FG_MADE_AT: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

/// How long frame generation's feature waits for a reading begun after
/// what was made ([`FG_MADE_AT`]): the sampler queries every quarter
/// second; a driver query blocked past this, the older reading decides,
/// less what wgpu allocated since.
#[cfg_attr(
    not(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64")))),
    allow(dead_code, reason = "builds with DLSS only")
)]
const FG_SAMPLE_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// The main thread's reading of the video memory, at each frame of a build
/// with DLSS: the sampler's budget and usage, when its query began,
/// and wgpu's bytes allocated as it ran (None: no reading, nothing held).
#[cfg_attr(
    not(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64")))),
    allow(dead_code, reason = "builds with DLSS only")
)]
pub(crate) fn fg_memory(reading: Option<(u64, u64, std::time::Instant, u64)>) {
    let reading = reading.map(|(budget, usage, began, then)| FgReading {
        began,
        budget,
        usage,
        then,
    });
    FG_MEMORY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .publish(reading, std::time::Instant::now());
}

/// Render targets, a DLSS feature or frame generation's images were made
/// now: frame generation's feature waits for a reading begun after them
/// ([`fg_room`]).
pub(crate) fn fg_allocated() {
    *FG_MADE_AT.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(std::time::Instant::now());
}

/// Marks [`fg_allocated`] when dropped: at every return of a function
/// that may make render targets.
pub(crate) struct FgAllocating;

impl Drop for FgAllocating {
    fn drop(&mut self) {
        fg_allocated();
    }
}

/// Streamline's warnings and errors already logged: the first of each is,
/// then one in [`LOG_REPEATS_EVERY`], with how many came. Two that come by
/// turns at each frame are counted apart.
#[cfg_attr(not(all(feature = "dlss", windows)), allow(dead_code, reason = "Windows' Streamline only"))]
struct LogRepeats(Vec<LogRepeat>);

#[cfg_attr(not(all(feature = "dlss", windows)), allow(dead_code, reason = "Windows' Streamline only"))]
struct LogRepeat {
    line: String,
    times: u64,
    last: std::time::Instant,
}

/// About ten seconds of frames.
#[cfg_attr(not(all(feature = "dlss", windows)), allow(dead_code, reason = "Windows' Streamline only"))]
const LOG_REPEATS_EVERY: u64 = 600;
/// A line that stopped for this long is logged again as a first.
#[cfg_attr(not(all(feature = "dlss", windows)), allow(dead_code, reason = "Windows' Streamline only"))]
const LOG_REPEATS_FORGET: std::time::Duration = std::time::Duration::from_secs(10);
/// Lines followed at once, the one longest unseen forgotten for another.
#[cfg_attr(not(all(feature = "dlss", windows)), allow(dead_code, reason = "Windows' Streamline only"))]
const LOG_REPEATS_KEPT: usize = 32;

#[cfg_attr(not(all(feature = "dlss", windows)), allow(dead_code, reason = "Windows' Streamline only"))]
impl LogRepeats {
    const fn new() -> Self {
        Self(Vec::new())
    }

    /// `text` came at `now`: how many times it did in a row, when it is to
    /// be logged.
    fn seen(&mut self, text: &str, now: std::time::Instant) -> Option<u64> {
        let line = log_line_kind(text);
        if let Some(of) = self.0.iter_mut().find(|of| of.line == line) {
            let stopped = now.saturating_duration_since(of.last) >= LOG_REPEATS_FORGET;
            of.times = if stopped { 1 } else { of.times + 1 };
            of.last = now;
            return (of.times == 1 || of.times.is_multiple_of(LOG_REPEATS_EVERY)).then_some(of.times);
        }
        if self.0.len() >= LOG_REPEATS_KEPT
            && let Some(oldest) = (0..self.0.len()).min_by_key(|&i| self.0[i].last)
        {
            self.0.swap_remove(oldest);
        }
        self.0.push(LogRepeat { line, times: 1, last: now });
        Some(1)
    }
}

/// A Streamline log line without what changes each time it comes: its
/// header's clock, thread and timestamp, sizes, a frame's number, an
/// address (more than eight hexadecimal digits). A result code (`0x` and up
/// to eight) stays: another code is another line.
#[cfg_attr(not(all(feature = "dlss", windows)), allow(dead_code, reason = "Windows' Streamline only"))]
fn log_line_kind(text: &str) -> String {
    let mut kind = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let end = rest.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(rest.len());
        if end == 0 {
            kind.push(first);
            rest = &rest[first.len_utf8()..];
            continue;
        }
        let (word, after) = rest.split_at(end);
        rest = after;
        let code = word.strip_prefix("0x").or_else(|| word.strip_prefix("0X"));
        let digits = code.unwrap_or(word);
        let hex = digits.bytes().all(|b| b.is_ascii_hexdigit());
        if hex && digits.len() > 8 {
            kind.push('#');
        } else if hex && code.is_some() {
            kind.push_str(word);
        } else {
            let mut number = false;
            for c in word.chars() {
                if !c.is_ascii_digit() {
                    kind.push(c);
                } else if !number {
                    kind.push('#');
                }
                number = c.is_ascii_digit();
            }
        }
    }
    kind
}

#[cfg(test)]
mod log_repeats_tests {
    use super::{LOG_REPEATS_EVERY, LOG_REPEATS_FORGET, LOG_REPEATS_KEPT, LogRepeats, log_line_kind};
    use std::time::{Duration, Instant};

    /// Streamline's line (its `log.cpp`): the clock, the thread, its own
    /// timestamp, the file and line, the function, the message.
    fn line(n: u64, message: &str) -> String {
        format!(
            "[14-{:02}-{:02}][streamline][error][tid:{}][{}s:{:03}ms:{:03}us]commonEntry.cpp:301[getConstants] {message}",
            n / 60 % 60,
            n % 60,
            1000 + n % 3,
            n,
            n % 1000,
            n * 7 % 1000
        )
    }

    /// The same failure at every frame: the first, then one in 600 with
    /// their count, whatever its clock, thread, frame and addresses say.
    #[test]
    fn a_line_repeated_each_frame_is_logged_once_in_600() {
        let start = Instant::now();
        let mut repeats = LogRepeats::new();
        let logged: Vec<_> = (0..LOG_REPEATS_EVERY * 2)
            .filter_map(|n| {
                let text = line(
                    n,
                    &format!("no constants for frame {n} at 0x{:016x} (00000{:011X})", n * 64, n * 31),
                );
                repeats.seen(&text, start + Duration::from_millis(16) * n as u32)
            })
            .collect();
        assert_eq!(logged, [1, LOG_REPEATS_EVERY, LOG_REPEATS_EVERY * 2]);
    }

    /// Two failures by turns at each frame are counted apart, and another
    /// one is logged at once.
    #[test]
    fn lines_by_turns_are_counted_apart() {
        let now = Instant::now();
        let mut repeats = LogRepeats::new();
        let mut logged = 0;
        for n in 0..100 {
            logged += usize::from(repeats.seen(&line(n, "no depth"), now).is_some());
            logged += usize::from(repeats.seen(&line(n, "no motion"), now).is_some());
        }
        assert_eq!(logged, 2);
        assert_eq!(repeats.seen(&line(100, "evaluate failed 0xbad00005"), now), Some(1));
        assert_eq!(repeats.seen(&line(101, "evaluate failed 0xbad00005"), now), None);
        assert_eq!(repeats.seen(&line(102, "evaluate failed 0xbad00002"), now), Some(1));
    }

    /// A failure that stopped and comes back later is logged again.
    #[test]
    fn a_line_back_after_a_pause_is_logged() {
        let now = Instant::now();
        let mut repeats = LogRepeats::new();
        assert_eq!(repeats.seen("no depth", now), Some(1));
        let soon = now + LOG_REPEATS_FORGET - Duration::from_millis(1);
        assert_eq!(repeats.seen("no depth", soon), None);
        assert_eq!(repeats.seen("no depth", soon + LOG_REPEATS_FORGET), Some(1));
        assert_eq!(repeats.seen("no depth", soon + LOG_REPEATS_FORGET), None);
    }

    /// Lines without end, each another: only the newest are followed.
    #[test]
    fn the_lines_followed_are_bounded() {
        let now = Instant::now();
        let mut repeats = LogRepeats::new();
        for n in 0..LOG_REPEATS_KEPT + 8 {
            let text = "x".repeat(n + 1);
            assert_eq!(repeats.seen(&text, now + Duration::from_millis(n as u64)), Some(1));
        }
        assert_eq!(repeats.0.len(), LOG_REPEATS_KEPT);
        let last = "x".repeat(LOG_REPEATS_KEPT + 8);
        assert_eq!(repeats.seen(&last, now + Duration::from_secs(1)), None);
        assert_eq!(repeats.seen("x", now + Duration::from_secs(1)), Some(1));
    }

    #[test]
    fn a_line_without_what_changes() {
        assert_eq!(log_line_kind("[14-02-33][tid:9128] 3840x2160 é"), "[#-#-#][tid:#] #x# é");
        assert_eq!(log_line_kind("eErrorNGXFailed 0xbad00005"), "eErrorNGXFailed 0xbad00005");
        assert_eq!(log_line_kind("at 0x7ff6a1b2c3d4, 000001F2A3B4C5D6"), "at #, #");
        assert_eq!(log_line_kind(""), "");
    }
}

/// Why frame generation's feature is given back as the window resizes
/// ([`fg_let_go`]): the one reason that keeps a hold for video memory.
pub(crate) const FG_RESIZED: &str = "the window resized";

/// Whether a hold for video memory stays as frame generation's feature is
/// given back `why`: through a resize, which makes no feature at any size
/// (one is made again only once a reading has room, `fg_made_again`, and
/// the hold is said once, not again at each size); lifted otherwise.
#[cfg_attr(
    not(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64")))),
    allow(dead_code, reason = "builds with DLSS only")
)]
fn fg_hold_kept(why: &str) -> bool {
    why == FG_RESIZED
}

/// A frame generation evaluate that failed (`Dlss::generate`): why, for
/// the log, and the commands recorded before it failed, to submit all the
/// same: making the feature records into them (sl-ngx's README).
pub(crate) struct FgFailed {
    pub error: String,
    pub commands: Option<wgpu::CommandBuffer>,
}

impl From<String> for FgFailed {
    fn from(error: String) -> Self {
        Self { error, commands: None }
    }
}

impl From<&str> for FgFailed {
    fn from(error: &str) -> Self {
        Self::from(String::from(error))
    }
}

/// Frame generation's feature as sl-ngx holds it after an evaluate of
/// `shape`, from the evaluate's `sl::Result` (`code`; `None` where it
/// failed before the evaluate) and the feature `before` it (sl-ngx's
/// README): `eOk`, and `eErrorComputeFailed` (NGX made or had it and
/// refused the frame), keep this shape's; `eErrorNGXFailed` says NGX did
/// not make it, none is kept and the next evaluate makes it; any other
/// error comes before NGX is called and leaves it as it was.
#[cfg_attr(
    not(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64")))),
    allow(dead_code, reason = "builds with DLSS only")
)]
fn fg_made_after<S: Copy>(code: Option<i32>, shape: S, before: Option<S>) -> Option<S> {
    // (`sl::Result`'s values: `eOk`, `eErrorNGXFailed`, `eErrorComputeFailed`)
    const OK: i32 = 0;
    const NGX_FAILED: i32 = 15;
    const COMPUTE_FAILED: i32 = 22;
    match code {
        Some(OK | COMPUTE_FAILED) => Some(shape),
        Some(NGX_FAILED) => None,
        _ => before,
    }
}

/// `AURORA_DLSS_FG_FAIL`'s generations to fail (and the configurations of
/// `AURORA_SURFACE_REFUSE`, present.rs): `<from>` every one from that one
/// on, `<from>-<to>` those two and what is between.
pub(crate) fn fg_fail_range(value: &str) -> Option<std::ops::RangeInclusive<u64>> {
    let (from, to) = match value.split_once('-') {
        Some((from, to)) => (from, to.trim().parse().ok()?),
        None => (value, u64::MAX),
    };
    Some(from.trim().parse().ok()?..=to)
}

/// The room for frame generation's feature, as its gate reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FgRoom {
    /// no reading, and none to wait for: made, as before
    Unknown,
    /// the reading began before the last made ([`FG_MADE_AT`]), or the
    /// sampler's first has not come: not made yet, said nowhere (a
    /// quarter second, the frames as drawn)
    Waiting,
    /// bytes free, negative past the budget
    Free(i64),
}

/// The room left for frame generation's feature `now`, with `allocated`
/// bytes of wgpu's: none decided until the reading began after the last
/// thing made (`made_at`), or [`FG_SAMPLE_WAIT`] went by without one.
/// Without a reading, the sampler's first is waited for as long, from the
/// first frame that had none (`no_reading_since`); none by then, or no
/// sampler, the feature is made as before.
#[cfg_attr(
    not(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64")))),
    allow(dead_code, reason = "builds with DLSS only")
)]
fn fg_room_at(
    reading: Option<FgReading>,
    made_at: Option<std::time::Instant>,
    no_reading_since: Option<std::time::Instant>,
    now: std::time::Instant,
    allocated: u64,
) -> FgRoom {
    let Some(r) = reading else {
        if no_reading_since.is_some_and(|at| now.saturating_duration_since(at) < FG_SAMPLE_WAIT) {
            return FgRoom::Waiting;
        }
        return FgRoom::Unknown;
    };
    if made_at.is_some_and(|at| r.began <= at && now.saturating_duration_since(at) < FG_SAMPLE_WAIT) {
        return FgRoom::Waiting;
    }
    FgRoom::Free(fg_room_now(r.budget, r.usage, allocated, r.then))
}

/// The room left, in bytes: the budget less the usage sampled, less what
/// wgpu allocated since (`allocated` now, `then` at the sample; freed
/// since counts nothing, the next sample sees it). Negative past the budget.
#[cfg_attr(
    not(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64")))),
    allow(dead_code, reason = "builds with DLSS only")
)]
fn fg_room_now(budget: u64, usage: u64, allocated: u64, then: u64) -> i64 {
    let since = allocated.saturating_sub(then);
    i64::try_from(budget)
        .unwrap_or(i64::MAX)
        .saturating_sub(i64::try_from(usage).unwrap_or(i64::MAX))
        .saturating_sub(i64::try_from(since).unwrap_or(i64::MAX))
}

/// The room for frame generation's feature now, read on the render thread
/// as NGX is about to make it: wgpu's bytes allocated read here, so what
/// this frame made counts.
#[cfg_attr(
    not(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64")))),
    allow(dead_code, reason = "builds with DLSS only")
)]
pub(crate) fn fg_room(device: &wgpu::Device) -> FgRoom {
    let memory = *FG_MEMORY.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let made_at = *FG_MADE_AT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    fg_room_at(
        memory.reading,
        made_at,
        memory.no_reading_since,
        std::time::Instant::now(),
        crate::vram::allocated(device),
    )
}

/// The video memory frame generation's feature takes at a display size,
/// in bytes: NVIDIA's estimates (DLSS-G Programming Guide, *Memory
/// Cost*: 272 MB at 1080p, 489 MB at 1440p, 725 MB at 4K), between them
/// by the pixels, past them at the nearest one's bytes a pixel.
#[cfg_attr(
    not(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64")))),
    allow(dead_code, reason = "builds with DLSS only")
)]
fn fg_need(size: (u32, u32)) -> u64 {
    const MB: f64 = (1u64 << 20) as f64;
    const TABLE: [(f64, f64); 3] = [
        (1920.0 * 1080.0, 272.0 * MB),
        (2560.0 * 1440.0, 489.0 * MB),
        (3840.0 * 2160.0, 725.0 * MB),
    ];
    let pixels = f64::from(size.0) * f64::from(size.1);
    let (first, last) = (TABLE[0], TABLE[TABLE.len() - 1]);
    let bytes = if pixels <= first.0 {
        first.1 * pixels / first.0
    } else if pixels >= last.0 {
        last.1 * pixels / last.0
    } else {
        TABLE
            .windows(2)
            .find(|w| pixels <= w[1].0)
            .map_or(last.1, |w| w[0].1 + (w[1].1 - w[0].1) * (pixels - w[0].0) / (w[1].0 - w[0].0))
    };
    bytes as u64
}

/// Whether frame generation's feature, `need` bytes, may be made with
/// `room` bytes free (`fg_memory`). Asked only before it is made, never of
/// one made: no margin is needed against making and freeing it by turns.
/// Without a reading it is made, as before.
#[cfg_attr(
    not(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64")))),
    allow(dead_code, reason = "builds with DLSS only")
)]
fn fg_fits(room: Option<i64>, need: u64) -> bool {
    room.is_none_or(|room| room >= i64::try_from(need).unwrap_or(i64::MAX))
}

/// Windows' frame generation, turned off at a window size by statuses other
/// than OK: tried once more at that size after this long, so a status of a
/// moment (a present Streamline could not make as the window started) does
/// not keep it off until the window is resized.
#[cfg_attr(not(all(feature = "dlss", windows)), allow(dead_code, reason = "Windows' frame generation only"))]
const FG_RETRY: std::time::Duration = std::time::Duration::from_secs(2);

/// Presents in a row read OK after which a size that fails again is given
/// its one try again ([`FG_RETRY`]) anew: about ten seconds of frames.
#[cfg_attr(not(all(feature = "dlss", windows)), allow(dead_code, reason = "Windows' frame generation only"))]
const FG_OK_RUN: u32 = 600;

/// Whether a size frame generation was turned off at (`since`) is tried
/// again `now`: once, [`FG_RETRY`] later. A size that fails after that try
/// stays off until the window takes another (DLSS-G guide §14.3: on in an
/// invalid state, it paints the frame pink).
#[cfg_attr(not(all(feature = "dlss", windows)), allow(dead_code, reason = "Windows' frame generation only"))]
fn fg_retry_due(since: Option<std::time::Instant>, retried: bool, now: std::time::Instant) -> bool {
    !retried && since.is_some_and(|since| now.saturating_duration_since(since) >= FG_RETRY)
}

/// How many of `slInit`'s features (DLSS, Ray Reconstruction, Reflex,
/// PCL, frame generation, in that order) Windows' Streamline loads: frame
/// generation (`fg`) with the Reflex and PCL it needs, Reflex and PCL alone
/// for the Reflex setting (`reflex`), else DLSS and Ray Reconstruction.
#[cfg_attr(
    not(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64")))),
    allow(dead_code, reason = "builds with DLSS only")
)]
fn features_loaded(fg: bool, reflex: bool) -> usize {
    if fg {
        5
    } else if reflex {
        4
    } else {
        2
    }
}

/// Ray Reconstruction for the photos, films and 360° captures once it was
/// refused for one (its render targets, its guides, its feature or its
/// evaluate): they draw super resolution, then try it again by themselves as
/// one begins with enough more video memory free, or once, a minute later,
/// with three quarters of it. Decided as a capture
/// begins and never during one: its parts all draw the same way.
#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(
    not(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64")))),
    allow(dead_code, reason = "builds with DLSS only")
)]
struct SnapshotRr {
    /// What is drawn now, and refused when it is: a photo and a film under
    /// way at once, one decision for both, take turns.
    drawing: Drawing,
    /// The largest part the capture under way drew with Ray
    /// Reconstruction, 0 for none.
    drew: u64,
    /// The last refusal, until a capture as large draws with Ray
    /// Reconstruction to its end: a smaller one that does (the Photo window's preview)
    /// says nothing of it.
    refused: Option<SnapshotRefused>,
    /// The captures draw super resolution.
    held: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SnapshotRefused {
    /// The video memory free as the refused capture began: not enough for
    /// `pixels` (none: no reading, nothing to compare another with).
    room: Option<i64>,
    /// The largest part refused.
    pixels: u64,
    times: u32,
    /// When it was refused, the last time.
    at: std::time::Instant,
}

/// What a capture's start changed, for the log, in bytes.
#[derive(Debug, PartialEq, Eq)]
enum SnapshotRrChange {
    Tried { room: i64, need: i64 },
    Held { room: i64, need: i64 },
}

#[cfg_attr(
    not(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64")))),
    allow(dead_code, reason = "builds with DLSS only")
)]
impl SnapshotRr {
    const NEW: Self = Self {
        drawing: Drawing { room: None, pixels: 0 },
        drew: 0,
        refused: None,
        held: false,
    };

    /// The video memory to have free beyond the refused capture's, so that
    /// what comes and goes from one second to the next does not try it
    /// again for the same refusal.
    const MARGIN: i64 = 256 << 20;

    /// Refusals after which only Try again or another model tries it: more
    /// video memory did not help, and each costs its photo a compile.
    const TRIES: u32 = 3;

    /// The video memory a capture whose largest part has `pixels` waits
    /// for, with a reading taken at `read`: the refused one's by the pixels, and the margin. The
    /// first refusal, once its readings have left the sampler's window, asks
    /// for three quarters of what there was: another program may have taken
    /// the memory for a moment, between a reading and the refusal, and what
    /// comes back is then never more than before, less what the viewer took
    /// since (a photo leaves it 1 to 2 GB larger). Of what there was, for
    /// larger parts too: a session's first photo is drawn in more parts
    /// than the next ones, whose size may ask for more than the card has.
    /// The minute runs from the refusal, not from the reading the refused
    /// capture began with: a film refused after minutes of it would be
    /// tried again at once. None: nothing to wait for, only Try again or
    /// another model ends the refusal.
    fn need(&self, pixels: u64, read: std::time::Instant) -> Option<i64> {
        let refused = self.refused.filter(|r| r.times < Self::TRIES)?;
        let then = refused.room?;
        let room = scaled(then, pixels, refused.pixels);
        let settled = refused.times == 1 && read.saturating_duration_since(refused.at) > crate::vram::BUDGET_WINDOW;
        Some(if settled {
            (room.min(then) / 4 * 3).max(Self::MARGIN)
        } else {
            room.saturating_add(Self::MARGIN)
        })
    }

    fn waits(&self) -> bool {
        self.refused.is_some_and(|r| r.times < Self::TRIES && r.room.is_some())
    }

    /// A capture begins (`snapshot_begins`), its `room` read at `read`: a
    /// driver that answers no more leaves an old reading, and the minute
    /// after a refusal ([`Self::need`]) is counted to it, not to now.
    fn begins(&mut self, room: Option<i64>, pixels: u64, follows: bool, read: std::time::Instant) -> Option<SnapshotRrChange> {
        self.ends();
        self.drawing = Drawing { room, pixels };
        self.refused?;
        let fits = self.need(pixels, read).zip(room);
        let was = self.held;
        self.held = fits.is_none_or(|(need, room)| room < need) || (was && follows);
        let (need, room) = fits.filter(|_| was != self.held)?;
        Some(if self.held {
            SnapshotRrChange::Held { room, need }
        } else {
            SnapshotRrChange::Tried { room, need }
        })
    }

    /// Ray Reconstruction refused for the capture under way: super
    /// resolution draws the rest of it. Whether this is news.
    fn refuse(&mut self, now: std::time::Instant) -> bool {
        if self.held {
            return false;
        }
        self.held = true;
        self.drew = 0;
        let (before, times) = self.refused.map_or((0, 0), |r| (r.pixels, r.times));
        let pixels = before.max(self.drawing.pixels);
        self.refused = Some(SnapshotRefused {
            room: self.drawing.room.map(|room| scaled(room, pixels, self.drawing.pixels)),
            pixels,
            times: times + 1,
            at: now,
        });
        true
    }

    /// Another photo or film under the same decision (`snapshot_draws`).
    fn draws(&mut self, drawing: Drawing) {
        self.drawing = drawing;
    }

    /// A part of `pixels` drew with Ray Reconstruction.
    fn drawn(&mut self, pixels: u64) {
        self.drew = self.drew.max(pixels);
    }

    /// The capture is over, finished or stopped: none of its parts refused
    /// and one as large as the refused drawn with Ray Reconstruction, it
    /// ends the refusal. Not at its first part: a
    /// later one refused would count from one again ([`Self::TRIES`]).
    fn ends(&mut self) {
        let drew = std::mem::take(&mut self.drew);
        if !self.held && drew > 0 && self.refused.is_some_and(|r| drew >= r.pixels) {
            self.refused = None;
        }
    }

    /// Another device, Try again or another model: whether there was a
    /// refusal to forget.
    fn forget(&mut self) -> bool {
        self.held = false;
        self.drew = 0;
        self.refused.take().is_some()
    }
}

/// A photo or a film, for the captures' Ray Reconstruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Drawing {
    /// The video memory free as it began, in bytes, negative past the
    /// budget (none without a reading).
    pub room: Option<i64>,
    /// The pixels of its largest part.
    pub pixels: u64,
}

/// A photo or film under way, from its first frame to its last.
#[derive(Debug, Clone, Copy)]
struct Job {
    /// its number (none: a 360° capture's faces)
    id: Option<u64>,
    drawing: Drawing,
}

impl Job {
    /// The job numbered `id`, of `pixels`, is this one, not one that begins.
    /// The faces of a 360° capture, without a number, follow each other at
    /// one size.
    fn is(&self, id: Option<u64>, pixels: Option<u64>) -> bool {
        self.id == id && (id.is_some() || pixels == Some(self.drawing.pixels))
    }
}

/// The photo, film or 360° capture under way, for the captures' Ray
/// Reconstruction: what begins a new decision ([`snapshot_begins`]), what
/// ends it ([`snapshot_ends`]), and what is drawn under it
/// ([`snapshot_draws`]).
#[derive(Default)]
pub(crate) struct CaptureOpen(Option<OpenCapture>);

struct OpenCapture {
    /// the photo under way, the film's frames between its parts included
    photo: Option<Job>,
    /// the film, the window's frames and the photos between its own included
    film: Option<Job>,
    /// the one of the two drawn now
    drawing: Drawing,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CaptureTurn {
    Begins,
    Ends,
}

impl CaptureOpen {
    pub(crate) fn is_open(&self) -> bool {
        self.0.is_some()
    }

    /// What is drawn now, what a refusal counts by.
    pub(crate) fn drawing(&self) -> Option<Drawing> {
        self.0.as_ref().map(|open| open.drawing)
    }

    /// A frame, with `room` bytes of video memory free: `photo`, the photo
    /// under way (its job's number, none for a 360° capture's face, and the
    /// pixels of its largest part), `film`, the pixels of the film's frame
    /// it captures (neither: the window's), `film_job`, the number of the
    /// film rendered to files.
    ///
    /// A photo or film that begins while another is under way shares its
    /// decision, whatever its size: the other's parts all draw the same
    /// way. One that begins as none is decides anew, with a window's frame
    /// before it or none.
    pub(crate) fn turn(
        &mut self,
        photo: Option<(Option<u64>, u64)>,
        film: Option<u64>,
        film_job: Option<u64>,
        room: Option<i64>,
    ) -> Option<CaptureTurn> {
        let before = self.0.take();
        let photo_before = before
            .as_ref()
            .and_then(|open| open.photo)
            .filter(|job| photo.is_some_and(|(id, pixels)| job.is(id, Some(pixels))));
        let film_before = before.as_ref().and_then(|open| open.film).filter(|job| job.is(film_job, film));
        let goes_on = photo_before.is_some() || film_before.is_some();
        let begins = |id, pixels| Job {
            id,
            drawing: Drawing { room, pixels },
        };
        let photo = photo.map(|(id, pixels)| photo_before.unwrap_or_else(|| begins(id, pixels)));
        let frame = film.map(|pixels| film_before.unwrap_or_else(|| begins(film_job, pixels)));
        // (the window's frame between two of the film's: nothing new drawn)
        let drawn = frame.or(photo).map(|job| job.drawing);
        let ended = before.is_some() && !goes_on;
        let drawing = drawn.or_else(|| before.filter(|_| goes_on).map(|open| open.drawing));
        self.0 = drawing.map(|drawing| OpenCapture {
            photo,
            film: frame.or(film_before),
            drawing,
        });
        match &self.0 {
            Some(_) => (!goes_on).then_some(CaptureTurn::Begins),
            None => ended.then_some(CaptureTurn::Ends),
        }
    }
}

/// The room `pixels` take where `room` bytes were for `of` pixels, none
/// past the budget.
#[cfg_attr(
    not(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64")))),
    allow(dead_code, reason = "builds with DLSS only")
)]
fn scaled(room: i64, pixels: u64, of: u64) -> i64 {
    let room = i128::from(room.max(0)) * i128::from(pixels) / i128::from(of.max(1));
    i64::try_from(room).unwrap_or(i64::MAX)
}

pub(crate) use imp::{
    Dlss, closing, default_folder, fg_dropped, fg_held_for_memory, fg_let_go, fg_ready, fg_restart, fg_unavailable, fg_waiting_for_memory,
    fg_wanted, folder_named, hooks_swapchains, instance, left_behind, nr_retry, nr_set_config, nr_status, nr_wanted, optimal_size,
    reflex_ready, reflex_restart, reflex_wanted, refused_here, refused_memory, request_device, resizing, retry, retry_asked, rr_device,
    rr_probe, rr_ready, rr_ready_on, rr_refused_here, rr_retry, rr_targets_refused, rr_wanted, set_fg_at_start, set_reflex,
    set_reflex_at_start, snapshot_begins, snapshot_draws, snapshot_ends, snapshot_rr_refused, snapshot_rr_refused_here,
    snapshot_rr_targets_refused, snapshot_rr_waits, support, support_on, wanted,
};
#[cfg(all(feature = "dlss", target_os = "linux"))]
pub(crate) use imp::{Presenter, pause_presenter, present_pace, presenter_ever_started, reflex_sleep, update};
#[cfg(windows)]
pub(crate) use imp::{fg_ever_loaded, forget_instance, reflex_rest, swapchains_past_streamline, xr_entry};
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(crate) use imp::{opened_for_xr, opening_device, xr_device_extensions, xr_instance_extensions};
#[cfg(all(feature = "dlss", windows, target_arch = "x86_64"))]
pub(crate) use imp::{win_reflex_sleep, win_simulation_end};

/// What Preferences says of Streamline's no to frame generation, `code`
/// (an `sl::Result`, `name` its name): the reasons the user can act on
/// (Windows' GPU scheduling or version, the driver, the DLSS folder), the
/// card, or the answer itself (DLSS-G guide, *Checking DLSS-G's support*).
#[cfg_attr(
    not(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64")))),
    allow(dead_code, reason = "builds with DLSS only")
)]
fn unavailable_of(code: i32, name: &'static str) -> crate::DlssFgUnavailable {
    use crate::DlssFgUnavailable as U;
    match code {
        2 => U::DriverOutOfDate,    // eErrorDriverOutOfDate
        3 => U::WindowsOutOfDate,   // eErrorOSOutOfDate
        4 => U::GpuSchedulingOff,   // eErrorOSDisabledHWS
        7 | 32 => U::Card,          // eErrorAdapterNotSupported, eErrorFeatureNotSupported
        31 | 34 => U::FilesMissing, // eErrorFeatureMissing, eErrorFeatureFailedToLoad
        _ => U::Other(name),
    }
}

/// Windows' Reflex: the frames whose simulation the main thread marked.
/// Streamline's PCL guide (§3) marks the simulation's start before its work
/// and its end after it: the main thread's work, from its Reflex sleep to
/// the frame's hand-over (`imp::win_reflex_sleep`, `imp::win_simulation_end`).
/// The render thread then marks the submit's start alone; a frame the main
/// thread did not mark, start and end, has its three markers sent together
/// at the render thread's start (`Dlss::fg_begin`), as they all were before.
#[cfg_attr(
    not(all(feature = "dlss", windows, target_arch = "x86_64")),
    allow(dead_code, reason = "Windows' DLSS only")
)]
struct SimMarks {
    /// the frame whose start was marked, until its hand-over
    started: Option<u32>,
    /// the last frames whose start and end were both marked, until the
    /// render thread begins them (a few, should a frame be begun late; one
    /// it does not begin as the window's, a photo drawn offscreen, is
    /// written over)
    marked: [Option<u32>; 4],
    next: usize,
    /// the last frame the main thread slept for: a frame before it is a new
    /// renderer's, counting from 0 again (a recovery from a GPU loss)
    last: Option<u32>,
}

#[cfg_attr(
    not(all(feature = "dlss", windows, target_arch = "x86_64")),
    allow(dead_code, reason = "Windows' DLSS only")
)]
impl SimMarks {
    const fn new() -> Self {
        Self {
            started: None,
            marked: [None; 4],
            next: 0,
            last: None,
        }
    }

    /// The frame's simulation starts, after its sleep: true when its start
    /// is to be marked, once a frame (a frame that sleeps twice keeps the
    /// first). A frame before the last one is a new renderer's: the old
    /// one's marks, which its render thread will never begin, are
    /// forgotten, so that they are not taken for the new frames of the
    /// same numbers.
    fn start(&mut self, frame: u32) -> bool {
        if self.last.is_some_and(|last| frame < last) {
            *self = Self::new();
        }
        self.last = Some(frame);
        if self.started == Some(frame) || self.marked.contains(&Some(frame)) {
            return false;
        }
        self.started = Some(frame);
        true
    }

    /// The start of `frame` was not marked after all (the call failed).
    fn cancel(&mut self, frame: u32) {
        if self.started == Some(frame) {
            self.started = None;
        }
    }

    /// The frame is handed over to the render thread: true when its end is
    /// to be marked, its start having been.
    fn end(&mut self, frame: u32) -> bool {
        if self.started != Some(frame) {
            return false;
        }
        self.started = None;
        self.marked[self.next] = Some(frame);
        self.next = (self.next + 1) % self.marked.len();
        true
    }

    /// The render thread begins the frame: true when the main thread marked
    /// its simulation, start and end (once a frame).
    fn take(&mut self, frame: u32) -> bool {
        match self.marked.iter_mut().find(|m| **m == Some(frame)) {
            Some(m) => {
                *m = None;
                true
            }
            None => false,
        }
    }
}

/// The sl-ngx commit this viewer speaks to (Linux): `SL_NGX_COMMIT` in
/// scripts/dlss-setup.sh, which a test keeps the same. Its library is
/// `libsl_ngx.<first 12 digits>.so` in the DLSS folder, loaded before the
/// plain `libsl_ngx.so`, and built at start when missing ([`update`]).
#[cfg_attr(not(all(feature = "dlss", target_os = "linux")), allow(dead_code, reason = "Linux's DLSS only"))]
pub(crate) const SL_NGX_COMMIT: &str = "4d3cdb22b63b8d5558abd7aaa7236cc09aaec653";

/// `libsl_ngx.<commit>.so`: [`SL_NGX_COMMIT`]'s library.
#[cfg_attr(not(all(feature = "dlss", target_os = "linux")), allow(dead_code, reason = "Linux's DLSS only"))]
fn versioned_shim() -> String {
    format!("libsl_ngx.{}.so", &SL_NGX_COMMIT[..12])
}

/// The world's size under DLSS: the display size divided by the mode's
/// ratio, rounded up. Streamline's smallest accepted size is the display size over
/// the ratio rounded up (half of 2055 is 1028 for Performance), so FSR's
/// rounding down (`fsr::render_size`) is one pixel short at an odd size and
/// DLSS refuses it.
pub(crate) fn render_size(display: (u32, u32), ratio: f32) -> (u32, u32) {
    let ratio = ratio.max(1.0);
    let side = |d: u32| ((d as f32 / ratio).ceil() as u32).clamp(1, d.max(1));
    (side(display.0), side(display.1))
}

/// The exposure a DLSS feature works with.
#[cfg_attr(
    not(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64")))),
    allow(dead_code)
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DlssExposure {
    /// the viewer's, the whole exposure its tone mapping applies, in a
    /// texture tagged `kBufferTypeExposure`: NVIDIA's DLSS guide (Streamline,
    /// §4.0 and §5.0) "strongly advises" it to an engine that has one, as a
    /// guess of DLSS's own that differs from it trails, blurs or flickers
    Viewer,
    /// DLSS's own (`useAutoExposure`), `AURORA_DLSS_EXPOSURE=dlss`, the way
    /// before, to compare. (Without a tagged exposure Streamline and sl-ngx
    /// set DLSS's own anyway)
    Own,
    /// none: Ray Reconstruction takes neither (NVIDIA's RR guide: it
    /// ignores `useAutoExposure`)
    Rr,
}

#[cfg_attr(
    not(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64")))),
    allow(dead_code)
)]
impl DlssExposure {
    /// For Ray Reconstruction (`rr`) or super resolution, with
    /// `AURORA_DLSS_EXPOSURE`'s value.
    fn of(rr: bool, setting: Option<&str>) -> Self {
        if rr {
            DlssExposure::Rr
        } else if setting.is_some_and(|v| v.trim().eq_ignore_ascii_case("dlss")) {
            DlssExposure::Own
        } else {
            DlssExposure::Viewer
        }
    }

    /// For the log.
    fn name(self) -> &'static str {
        match self {
            DlssExposure::Viewer => "the viewer's",
            DlssExposure::Own => "DLSS's own (AURORA_DLSS_EXPOSURE=dlss)",
            DlssExposure::Rr => "none (Ray Reconstruction)",
        }
    }
}

#[cfg(test)]
mod snapshot_rr_tests {
    use super::{CaptureOpen, CaptureTurn, Drawing, SnapshotRr, SnapshotRrChange};
    use std::time::{Duration, Instant};

    const MB: i64 = 1 << 20;
    /// The Photo window's preview, and a large photo's part.
    const PREVIEW: u64 = 1024 * 768;
    const PHOTO: u64 = 2688 * 2048;

    /// A photo refused with `room` MB free.
    fn refused_photo(room: Option<i64>, now: Instant) -> SnapshotRr {
        let mut rr = SnapshotRr::NEW;
        assert_eq!(rr.begins(room.map(|r| r * MB), PHOTO, false, now), None);
        assert!(!rr.held, "nothing is held before a refusal");
        assert!(rr.refuse(now));
        assert!(rr.held && !rr.refuse(now), "the photo's next parts are refused no second time");
        rr
    }

    #[test]
    fn a_refused_photo_is_tried_again_with_more_memory_free() {
        let now = Instant::now();
        let mut rr = refused_photo(Some(300), now);
        assert!(rr.waits());
        // the same room, and one short of the margin: not tried
        rr.begins(Some(300 * MB), PHOTO, false, now);
        assert!(rr.held);
        rr.begins(Some(556 * MB - 1), PHOTO, false, now);
        assert!(rr.held);
        let tried = rr.begins(Some(556 * MB), PHOTO, false, now);
        assert_eq!(
            tried,
            Some(SnapshotRrChange::Tried {
                room: 556 * MB,
                need: 556 * MB
            })
        );
        assert!(!rr.held);
        // drawn to its end at that size, the refusal is over
        rr.drawn(PHOTO);
        assert!(rr.refused.is_some());
        rr.ends();
        assert_eq!(rr.refused, None);
        rr.begins(Some(10 * MB), PHOTO, false, now);
        assert!(!rr.held);
    }

    #[test]
    fn a_previews_success_leaves_the_photos_refusal() {
        let now = Instant::now();
        let mut rr = refused_photo(Some(1000), now);
        // a seventh of the pixels, a seventh of the room, and the margin
        rr.begins(Some(1000 * MB), PREVIEW, false, now);
        assert!(!rr.held);
        rr.drawn(PREVIEW);
        rr.ends();
        assert!(rr.refused.is_some(), "a preview says nothing of a photo");
        // the next photo, with the same room, is held before it starts
        let held = rr.begins(Some(1000 * MB), PHOTO, false, now);
        assert_eq!(
            held,
            Some(SnapshotRrChange::Held {
                room: 1000 * MB,
                need: 1256 * MB
            })
        );
        assert!(rr.held);
    }

    #[test]
    fn a_capture_right_after_another_is_not_tried_again() {
        let now = Instant::now();
        // a film's frames, a burst of photos: no compile between them
        let mut rr = refused_photo(Some(300), now);
        rr.begins(Some(9000 * MB), PHOTO, true, now);
        assert!(rr.held);
        rr.begins(Some(9000 * MB), PHOTO, false, now);
        assert!(!rr.held);
        // but one that does not fit is held at once
        rr.begins(Some(300 * MB), PHOTO, true, now);
        assert!(rr.held);
    }

    #[test]
    fn each_refusal_asks_for_more_and_the_third_waits_for_try_again() {
        let now = Instant::now();
        let mut rr = refused_photo(Some(300), now);
        rr.begins(Some(600 * MB), PHOTO, false, now);
        assert!(rr.refuse(now));
        assert_eq!(rr.need(PHOTO, now), Some(856 * MB));
        rr.begins(Some(900 * MB), PHOTO, false, now);
        assert!(rr.refuse(now));
        assert!(!rr.waits());
        rr.begins(Some(90_000 * MB), PREVIEW, false, now);
        assert!(rr.held);
        assert!(rr.forget());
        assert!(!rr.held && !rr.forget());
        rr.begins(Some(0), PHOTO, false, now);
        assert!(!rr.held);
    }

    #[test]
    fn a_refused_preview_keeps_the_photos_size() {
        let now = Instant::now();
        let mut rr = refused_photo(Some(0), now);
        rr.begins(Some(256 * MB), PREVIEW, false, now);
        assert!(rr.refuse(now));
        let refused = rr.refused.expect("refused twice");
        assert_eq!((refused.pixels, refused.times), (PHOTO, 2));
        assert_eq!(rr.need(PREVIEW, now), Some(512 * MB));
        assert_eq!(rr.need(PHOTO, now), Some(2048 * MB));
        // (and a preview drawn does not end it)
        rr.begins(Some(512 * MB), PREVIEW, false, now);
        rr.drawn(PREVIEW);
        rr.ends();
        assert!(rr.refused.is_some());
    }

    /// A 360° capture, a photo in parts: the first drew, a later one not.
    #[test]
    fn a_later_part_refused_still_counts() {
        let now = Instant::now();
        let mut rr = refused_photo(Some(300), now);
        for (times, room) in [(2, 600), (3, 900)] {
            rr.begins(Some(room * MB), PHOTO, false, now);
            assert!(!rr.held);
            rr.drawn(PHOTO);
            assert!(rr.refuse(now));
            rr.ends();
            assert_eq!(rr.refused.map(|r| r.times), Some(times));
        }
        assert!(!rr.waits());
    }

    #[test]
    fn without_a_reading_a_refusal_stays() {
        let now = Instant::now();
        let mut rr = refused_photo(None, now);
        assert!(!rr.waits());
        rr.begins(Some(90_000 * MB), PHOTO, false, now);
        assert!(rr.held);
        // and one lost later leaves it too
        let mut rr = refused_photo(Some(-200), now);
        assert_eq!(rr.need(PHOTO, now), Some(256 * MB), "past the budget counts as none free");
        rr.begins(None, PHOTO, false, now);
        assert!(rr.held && rr.waits());
    }

    /// Memory taken for a moment by another program: free again, it is
    /// what it was before the refusal, less what the viewer took since.
    #[test]
    fn a_minute_later_three_quarters_of_the_memory_is_enough_once() {
        let now = Instant::now();
        let later = now + Duration::from_secs(61);
        let mut rr = refused_photo(Some(8000), now);
        rr.begins(Some(7900 * MB), PHOTO, false, now + Duration::from_secs(59));
        assert!(rr.held, "the readings of the refusal still count");
        rr.begins(Some(5900 * MB), PHOTO, false, later);
        assert!(rr.held, "much less than before");
        rr.begins(Some(6000 * MB), PHOTO, false, later);
        assert!(!rr.held);
        // refused again, time alone tries it no more
        assert!(rr.refuse(later));
        let much_later = later + Duration::from_secs(3600);
        rr.begins(Some(6200 * MB), PHOTO, false, much_later);
        assert!(rr.held && rr.waits());
        rr.begins(Some(6256 * MB), PHOTO, false, much_later);
        assert!(!rr.held);
        // and never on a card with next to nothing free
        let mut rr = refused_photo(Some(100), now);
        rr.begins(Some(200 * MB), PHOTO, false, later);
        assert!(rr.held);
    }

    /// The first photo in four parts, the next whole: scaled to it, 8 GB
    /// free would ask for 32.
    #[test]
    fn a_minute_later_larger_parts_ask_for_no_more() {
        let now = Instant::now();
        let later = now + Duration::from_secs(61);
        let mut rr = refused_photo(Some(8000), now);
        assert_eq!(rr.need(4 * PHOTO, now), Some(32_256 * MB));
        assert_eq!(rr.need(4 * PHOTO, later), Some(6000 * MB));
        rr.begins(Some(6000 * MB), 4 * PHOTO, false, later);
        assert!(!rr.held);
        // refused again, it goes by that size
        assert!(rr.refuse(later));
        assert_eq!(rr.need(4 * PHOTO, later), Some(6256 * MB));
        assert_eq!(rr.need(PHOTO, later), Some(1756 * MB));
    }

    /// A driver that answers no more: the last reading, taken within the
    /// minute of the refusal, stays the last however late the capture.
    #[test]
    fn an_old_reading_is_no_minute_later() {
        let now = Instant::now();
        let mut rr = refused_photo(Some(8000), now);
        rr.begins(Some(8000 * MB), PHOTO, false, now - Duration::from_secs(1));
        assert!(rr.held);
        rr.begins(Some(8000 * MB), PHOTO, false, now + Duration::from_secs(30));
        assert!(rr.held);
        rr.begins(Some(8000 * MB), PHOTO, false, now + Duration::from_secs(61));
        assert!(!rr.held);
    }

    /// A frame with `mb` free: `photo`, the number and the size of the photo
    /// under way, `film`, the size of the film's frame it captures.
    fn turn(open: &mut CaptureOpen, photo: Option<(u64, u64)>, film: Option<u64>, film_job: Option<u64>, mb: i64) -> Option<CaptureTurn> {
        open.turn(photo.map(|(id, pixels)| (Some(id), pixels)), film, film_job, Some(mb * MB))
    }

    fn drawing(mb: i64, pixels: u64) -> Drawing {
        Drawing {
            room: Some(mb * MB),
            pixels,
        }
    }

    #[test]
    fn a_photo_in_the_middle_of_a_film_decides_nothing() {
        let mut open = CaptureOpen::default();
        let film = Some(1);
        assert_eq!(turn(&mut open, None, Some(PREVIEW), film, 0), Some(CaptureTurn::Begins));
        // the window's frame, a larger photo, the film's next frame
        assert_eq!(turn(&mut open, None, None, film, 0), None);
        assert_eq!(turn(&mut open, Some((1, PHOTO)), None, film, 0), None);
        assert_eq!(turn(&mut open, None, Some(PREVIEW), film, 0), None);
        // the film over, it ends with the window's frame
        assert_eq!(turn(&mut open, None, None, None, 0), Some(CaptureTurn::Ends));
        assert!(!open.is_open());
        assert_eq!(turn(&mut open, None, None, None, 0), None);
    }

    /// Refused at its own size, a smaller film drawn since does not end it.
    #[test]
    fn a_photo_refused_in_the_middle_of_a_film_counts_by_its_own_size() {
        let now = Instant::now();
        let mut open = CaptureOpen::default();
        turn(&mut open, None, Some(PREVIEW), Some(1), 0);
        assert_eq!(open.drawing().map(|d| d.pixels), Some(PREVIEW));
        // a photo's preview, the photo itself, a smaller last part of it
        // and the film's next frame
        // (a photo's job gives its largest part with each of them)
        for (photo, film, drawing) in [
            (Some((1, PREVIEW)), None, PREVIEW),
            (Some((2, PHOTO)), None, PHOTO),
            (Some((2, PHOTO)), None, PHOTO),
            (None, Some(PREVIEW), PREVIEW),
        ] {
            assert_eq!(turn(&mut open, photo, film, Some(1), 0), None);
            assert_eq!(open.drawing().map(|d| d.pixels), Some(drawing));
        }

        let mut rr = SnapshotRr::NEW;
        rr.begins(Some(8000 * MB), PREVIEW, false, now);
        rr.drawn(PREVIEW);
        rr.draws(drawing(7000, PHOTO));
        assert!(rr.refuse(now));
        rr.ends();
        assert_eq!(rr.refused.map(|r| (r.pixels, r.room)), Some((PHOTO, Some(7000 * MB))));
        // the next film draws with it, the photo's refusal stays
        rr.begins(Some(8000 * MB), PREVIEW, false, now);
        assert!(!rr.held);
        rr.drawn(PREVIEW);
        rr.ends();
        assert!(rr.refused.is_some());
        assert_eq!(rr.need(PHOTO, now), Some(7256 * MB));
        // and a film's own refusal after its photo is the film's
        let mut rr = SnapshotRr::NEW;
        rr.begins(Some(8000 * MB), PREVIEW, false, now);
        rr.draws(drawing(7000, PHOTO));
        rr.draws(drawing(8000, PREVIEW));
        assert!(rr.refuse(now));
        assert_eq!(rr.refused.map(|r| (r.pixels, r.room)), Some((PREVIEW, Some(8000 * MB))));
    }

    /// A film that began long before its refusal: no minute has passed.
    #[test]
    fn the_minute_runs_from_the_refusal() {
        let began = Instant::now();
        let refused = began + Duration::from_secs(300);
        let mut rr = SnapshotRr::NEW;
        rr.begins(Some(8000 * MB), PHOTO, false, began);
        assert!(rr.refuse(refused));
        rr.begins(Some(8000 * MB), PHOTO, false, refused + Duration::from_secs(5));
        assert!(rr.held);
        rr.begins(Some(8000 * MB), PHOTO, false, refused + Duration::from_secs(61));
        assert!(!rr.held);
    }

    #[test]
    fn a_larger_capture_decides_anew() {
        let mut open = CaptureOpen::default();
        // a photo saved as its preview ends, its parts, then the window
        assert_eq!(turn(&mut open, Some((1, PREVIEW)), None, None, 0), Some(CaptureTurn::Begins));
        assert_eq!(turn(&mut open, Some((2, PHOTO)), None, None, 0), Some(CaptureTurn::Begins));
        assert_eq!(turn(&mut open, Some((2, PHOTO)), None, None, 0), None);
        assert_eq!(turn(&mut open, None, None, None, 0), Some(CaptureTurn::Ends));
        // a film, a larger photo in its middle, and another photo right
        // after the film
        assert_eq!(turn(&mut open, None, Some(PHOTO), Some(1), 0), Some(CaptureTurn::Begins));
        assert_eq!(turn(&mut open, Some((3, PHOTO + 1)), None, Some(1), 0), None);
        assert_eq!(turn(&mut open, Some((4, PHOTO + 1)), None, None, 0), Some(CaptureTurn::Begins));
    }

    /// A photo begun in a film's middle that outlasts it draws its next
    /// parts as its first.
    #[test]
    fn a_photo_goes_on_past_its_films_end() {
        let mut open = CaptureOpen::default();
        turn(&mut open, None, Some(PREVIEW), Some(1), 3000);
        assert_eq!(turn(&mut open, Some((1, PHOTO)), None, Some(1), 7000), None);
        assert_eq!(turn(&mut open, Some((1, PHOTO)), None, None, 2000), None);
        assert_eq!(open.drawing(), Some(drawing(7000, PHOTO)));
        assert_eq!(turn(&mut open, None, None, None, 2000), Some(CaptureTurn::Ends));
    }

    /// The Photo window's preview refreshed as the one before it ends: the
    /// next one's first frame follows the last's, at the same size.
    #[test]
    fn a_photo_of_the_same_size_right_after_another_decides_anew() {
        let mut open = CaptureOpen::default();
        assert_eq!(turn(&mut open, Some((1, PREVIEW)), None, None, 300), Some(CaptureTurn::Begins));
        assert_eq!(turn(&mut open, Some((1, PREVIEW)), None, None, 200), None);
        assert_eq!(open.drawing(), Some(drawing(300, PREVIEW)));
        assert_eq!(turn(&mut open, Some((2, PREVIEW)), None, None, 3000), Some(CaptureTurn::Begins));
        assert_eq!(open.drawing(), Some(drawing(3000, PREVIEW)));
    }

    /// A 360° capture's faces have no number: one decision for the six, and
    /// another for a photo after them.
    #[test]
    fn the_faces_of_a_360_capture_go_on() {
        let mut open = CaptureOpen::default();
        let face = Some((None, PREVIEW));
        assert_eq!(open.turn(face, None, None, Some(300 * MB)), Some(CaptureTurn::Begins));
        for _ in 0..5 {
            assert_eq!(open.turn(face, None, None, Some(200 * MB)), None);
        }
        assert_eq!(open.drawing(), Some(drawing(300, PREVIEW)));
        assert_eq!(turn(&mut open, Some((1, PREVIEW)), None, None, 200), Some(CaptureTurn::Begins));
    }

    /// Each photo between two of a film's frames counts by its own size and
    /// the video memory it began with, the smaller one after the larger and
    /// one of the same size too, with the window's frame between them or
    /// none.
    #[test]
    fn two_photos_between_a_films_frames_count_each_by_its_own() {
        for window_between in [true, false] {
            for (room, pixels) in [(310, PREVIEW), (6000, PHOTO)] {
                let mut open = CaptureOpen::default();
                turn(&mut open, None, Some(PREVIEW), Some(1), 300);
                turn(&mut open, Some((1, PHOTO)), None, Some(1), 7000);
                assert_eq!(open.drawing(), Some(drawing(7000, PHOTO)));
                if window_between {
                    turn(&mut open, None, None, Some(1), 400);
                }
                assert_eq!(turn(&mut open, Some((2, pixels)), None, Some(1), room), None);
                assert_eq!(open.drawing(), Some(drawing(room, pixels)));
            }
        }
    }

    /// A film started between the parts of a photo draws as the photo does,
    /// and counts by its own size and start; the photo's next parts count by
    /// the photo's.
    #[test]
    fn a_film_started_during_a_photo_counts_by_its_own_size() {
        for (photo, film) in [(PHOTO, PREVIEW), (PREVIEW, PHOTO)] {
            let mut open = CaptureOpen::default();
            let photo_job = Some((1, photo));
            assert_eq!(turn(&mut open, photo_job, None, None, 7000), Some(CaptureTurn::Begins));
            for _ in 0..2 {
                assert_eq!(turn(&mut open, photo_job, Some(film), Some(1), 3000), None);
                assert_eq!(open.drawing(), Some(drawing(3000, film)));
                assert_eq!(turn(&mut open, photo_job, None, Some(1), 2000), None);
                assert_eq!(open.drawing(), Some(drawing(7000, photo)));
            }
            // the photo over, the film's frames go on as they began
            assert_eq!(turn(&mut open, None, None, Some(1), 5000), None);
            assert_eq!(turn(&mut open, None, Some(film), Some(1), 5000), None);
            assert_eq!(open.drawing(), Some(drawing(3000, film)));
            assert_eq!(turn(&mut open, None, None, None, 0), Some(CaptureTurn::Ends));
        }
    }

    /// Two films one after the other during one long photo, with a frame
    /// between them or none: the second counts by the memory free as it
    /// began.
    #[test]
    fn a_second_film_during_a_photo_counts_by_its_own_start() {
        for frame_between in [true, false] {
            let mut open = CaptureOpen::default();
            let photo = Some((1, PHOTO));
            turn(&mut open, photo, None, None, 7000);
            turn(&mut open, photo, Some(PREVIEW), Some(1), 3000);
            if frame_between {
                assert_eq!(turn(&mut open, photo, None, None, 2000), None);
            }
            assert_eq!(turn(&mut open, photo, Some(PREVIEW), Some(2), 300), None);
            assert_eq!(open.drawing(), Some(drawing(300, PREVIEW)));
        }
    }

    /// What the renderer does with a frame's turn.
    fn follow(rr: &mut SnapshotRr, open: &CaptureOpen, turn: Option<CaptureTurn>, now: Instant) {
        match (turn, open.drawing()) {
            (Some(CaptureTurn::Begins), Some(new)) => {
                rr.begins(new.room, new.pixels, false, now);
            }
            (Some(CaptureTurn::Ends), _) => rr.ends(),
            (None, Some(new)) => rr.draws(new),
            _ => {}
        }
    }

    /// A photo tried again, some of its parts drawn, then a larger film
    /// started: the photo is not over, and a refusal in it is its second.
    #[test]
    fn a_larger_film_does_not_end_the_photo_under_way() {
        let now = Instant::now();
        let mut rr = refused_photo(Some(300), now);
        let mut open = CaptureOpen::default();
        let photo = Some((1, PHOTO));
        let began = turn(&mut open, photo, None, None, 600);
        follow(&mut rr, &open, began, now);
        assert!(!rr.held);
        rr.drawn(PHOTO);
        let film = turn(&mut open, photo, Some(2 * PHOTO), Some(1), 500);
        follow(&mut rr, &open, film, now);
        assert!(!rr.held, "the photo's parts all draw the same way");
        let next = turn(&mut open, photo, None, Some(1), 400);
        follow(&mut rr, &open, next, now);
        assert!(rr.refuse(now));
        assert_eq!(rr.refused.map(|r| (r.times, r.pixels, r.room)), Some((2, PHOTO, Some(600 * MB))));
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Answers, DlssExposure, FG_RESIZED, FG_RETRY, FG_SAMPLE_WAIT, FgMemory, FgReading, FgRoom, SL_NGX_COMMIT, SimMarks, features_loaded,
        fg_fail_range, fg_fits, fg_hold_kept, fg_made_after, fg_need, fg_retry_due, fg_room_at, fg_room_now, lock_within, refused,
        render_size, unavailable_of,
    };
    use crate::DlssFgUnavailable as U;

    /// One number fails every generation from it on, two what is between
    /// them, anything else none.
    #[test]
    fn fg_fail_range_read() {
        assert_eq!(fg_fail_range("300"), Some(300..=u64::MAX));
        assert_eq!(fg_fail_range(" 300 - 309 "), Some(300..=309));
        for none in ["", "x", "300-", "-300"] {
            assert_eq!(fg_fail_range(none), None, "{none}");
        }
    }

    /// After frame generation's evaluate, sl-ngx holds this shape's
    /// feature on `eOk` and `eErrorComputeFailed` (22, the frame refused),
    /// none on `eErrorNGXFailed` (15, not made), and the one before on any
    /// other error, or one before the evaluate.
    #[test]
    fn fg_made_follows_sl_ngx_codes() {
        let (before, shape) = (Some(1), 2);
        assert_eq!(fg_made_after(Some(0), shape, before), Some(2));
        assert_eq!(fg_made_after(Some(22), shape, before), Some(2));
        assert_eq!(fg_made_after(Some(22), shape, None), Some(2));
        assert_eq!(fg_made_after(Some(15), shape, before), None);
        assert_eq!(fg_made_after(Some(20), shape, before), Some(1));
        assert_eq!(fg_made_after(Some(25), shape, None), None);
        assert_eq!(fg_made_after(None, shape, before), Some(1));
    }

    /// Super resolution works with the viewer's exposure unless
    /// `AURORA_DLSS_EXPOSURE=dlss` asks for DLSS's own; Ray Reconstruction
    /// takes none, whatever the variable says.
    #[test]
    fn super_resolution_takes_the_viewer_exposure_unless_asked() {
        assert_eq!(DlssExposure::of(false, None), DlssExposure::Viewer);
        assert_eq!(DlssExposure::of(false, Some("")), DlssExposure::Viewer);
        assert_eq!(DlssExposure::of(false, Some("viewer")), DlssExposure::Viewer);
        assert_eq!(DlssExposure::of(false, Some("dlss")), DlssExposure::Own);
        assert_eq!(DlssExposure::of(false, Some(" DLSS ")), DlssExposure::Own);
        assert_eq!(DlssExposure::of(true, None), DlssExposure::Rr);
        assert_eq!(DlssExposure::of(true, Some("dlss")), DlssExposure::Rr);
    }

    const MB: u64 = 1 << 20;

    /// Frame generation's memory follows NVIDIA's table at its sizes, and
    /// the pixels between and past them.
    #[test]
    fn frame_generation_needs_nvidias_estimate_at_its_size() {
        assert_eq!(fg_need((1920, 1080)) / MB, 272);
        assert_eq!(fg_need((2560, 1440)) / MB, 489);
        assert_eq!(fg_need((3840, 2160)) / MB, 725);
        // (a window taller than wide, between 1080p and 1440p)
        let tall = fg_need((1242, 2043));
        assert!(tall > 272 * MB && tall < 489 * MB, "{}", tall / MB);
        // past 4K at its bytes a pixel, and below 1080p at 1080p's
        assert_eq!(fg_need((7680, 4320)) / MB, 4 * 725);
        assert_eq!(fg_need((960, 540)) / MB, 272 / 4);
    }

    /// Made with room for it, not with the memory full; without a reading,
    /// as before.
    #[test]
    fn the_room_for_frame_generation_counts_what_was_allocated_since_the_sample() {
        // 800 MB free at the sample, then frame generation's own images
        // (285 MB at 4K) made before the next one: 515 MB, short of 725
        let room = fg_room_now(10_000 * MB, 9_200 * MB, 2_285 * MB, 2_000 * MB);
        assert_eq!(room, 515 * MB as i64);
        assert!(!fg_fits(Some(room), fg_need((3840, 2160))));
        // freed since counts nothing: the next sample sees it
        assert_eq!(fg_room_now(10_000 * MB, 9_200 * MB, 1_500 * MB, 2_000 * MB), 800 * MB as i64);
        // past the budget: negative, never wrapped
        assert_eq!(fg_room_now(1_000 * MB, 1_200 * MB, 0, 0), -200 * MB as i64);
    }

    /// What wgpu allocated after the reading's query began is counted
    /// (as allocated since).
    #[test]
    fn the_room_for_frame_generation_counts_from_before_the_reading_began() {
        // 800 MB free at the sample, 200 MB of textures made after its
        // query: 600 MB, short of 4K's 725
        let room = fg_room_now(10_000 * MB, 9_200 * MB, 2_200 * MB, 2_000 * MB);
        assert_eq!(room, 600 * MB as i64);
        assert!(!fg_fits(Some(room), fg_need((3840, 2160))));
    }

    #[test]
    fn frame_generation_waits_for_a_reading_begun_after_what_was_made() {
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let reading = |began| {
            Some(FgReading {
                began,
                budget: 10_000 * MB,
                usage: 9_200 * MB,
                then: 2_000 * MB,
            })
        };
        // no reading, and no sampler to wait for: made, as before
        assert_eq!(fg_room_at(None, Some(at(0)), None, at(10), 0), FgRoom::Unknown);
        // the sampler's first reading not come yet: not decided yet, for
        // as long as a reading begun after what was made is waited for
        assert_eq!(fg_room_at(None, Some(at(5)), Some(at(0)), at(10), 0), FgRoom::Waiting);
        // counted from the first frame without one, not from what was made
        // since, so a sampler that never answers holds it no longer
        assert_eq!(
            fg_room_at(None, Some(at(1_999)), Some(at(0)), at(0) + FG_SAMPLE_WAIT, 0),
            FgRoom::Unknown
        );
        // targets or a DLSS feature made after the reading's query began
        // (NGX's own memory is in no counter of wgpu's): not decided yet
        assert_eq!(fg_room_at(reading(at(0)), Some(at(5)), None, at(10), 2_000 * MB), FgRoom::Waiting);
        // a reading begun after them decides
        assert_eq!(
            fg_room_at(reading(at(6)), Some(at(5)), None, at(300), 2_000 * MB),
            FgRoom::Free(800 * MB as i64)
        );
        // less what wgpu allocated since that reading, read at the gate
        assert_eq!(
            fg_room_at(reading(at(6)), Some(at(5)), None, at(300), 2_285 * MB),
            FgRoom::Free(515 * MB as i64)
        );
        // a sampler blocked past the wait: the older reading decides
        let late = at(5) + FG_SAMPLE_WAIT;
        assert_eq!(
            fg_room_at(reading(at(0)), Some(at(5)), None, late, 2_000 * MB),
            FgRoom::Free(800 * MB as i64)
        );
        // nothing made since start: the reading decides
        assert_eq!(
            fg_room_at(reading(at(0)), None, None, at(1), 2_000 * MB),
            FgRoom::Free(800 * MB as i64)
        );
    }

    /// What the main thread publishes always holds a reading or since when
    /// one is waited for, so the gate never takes it for a build without a
    /// sampler: at the first reading, and at the first after they stopped
    /// (a new device, whose sampler has not answered yet).
    #[test]
    fn a_published_reading_ends_its_wait_and_none_starts_it() {
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let room = |m: &FgMemory, now| fg_room_at(m.reading, None, m.no_reading_since, now, 2_000 * MB);
        let reading = |began| FgReading {
            began,
            budget: 10_000 * MB,
            usage: 9_200 * MB,
            then: 2_000 * MB,
        };
        let free = FgRoom::Free(800 * MB as i64);
        let mut memory = FgMemory::NONE;
        // nothing published: no sampler to wait for
        assert_eq!(room(&memory, at(0)), FgRoom::Unknown);
        // waited for from the first frame without one, not from the last
        memory.publish(None, at(0));
        memory.publish(None, at(16));
        assert_eq!((memory.reading, memory.no_reading_since), (None, Some(at(0))));
        assert_eq!(room(&memory, at(16)), FgRoom::Waiting);
        assert_eq!(room(&memory, at(0) + FG_SAMPLE_WAIT), FgRoom::Unknown);
        // the first reading ends the wait and decides
        memory.publish(Some(reading(at(20))), at(32));
        assert_eq!((memory.reading, memory.no_reading_since), (Some(reading(at(20))), None));
        assert_eq!(room(&memory, at(32)), free);
        // readings stopped: a wait of its own, then the next one decides
        memory.publish(None, at(5_000));
        assert_eq!((memory.reading, memory.no_reading_since), (None, Some(at(5_000))));
        assert_eq!(room(&memory, at(5_016)), FgRoom::Waiting);
        memory.publish(Some(reading(at(5_020))), at(5_032));
        assert_eq!(room(&memory, at(5_032)), free);
    }

    #[test]
    fn frame_generation_is_made_only_with_room_for_it() {
        let need = fg_need((3840, 2160));
        // the crash: 58 MB free at 4K
        assert!(!fg_fits(Some(58 * MB as i64), need));
        // the 4K creation that survived with about 894 MB free
        assert!(fg_fits(Some(894 * MB as i64), need));
        // just enough, and just short
        assert!(fg_fits(Some(need as i64), need));
        assert!(!fg_fits(Some(need as i64 - 1), need));
        // past the budget
        assert!(!fg_fits(Some(-(100 * MB as i64)), need));
        assert!(fg_fits(None, need));
    }

    /// A resize while frame generation is held for video memory keeps the
    /// hold: no feature exists at the new size either until a reading has
    /// room, so Preferences and the crash reports go on saying it is not
    /// running, and the log says the hold once, not at each size. Every
    /// other reason the feature goes lifts it.
    #[test]
    fn a_resize_keeps_frame_generation_held_for_video_memory() {
        assert!(fg_hold_kept(FG_RESIZED));
        for why in [
            "off",
            "the render targets short of video memory",
            "its images refused by the video memory",
            "the window's DLSS failed",
        ] {
            assert!(!fg_hold_kept(why), "{why}");
        }
    }

    /// Windows' Reflex: a frame the main thread slept for and handed over
    /// has its simulation marked there, start and end, and the render
    /// thread marks the submit's start alone, once.
    #[test]
    fn simulation_marked_by_the_main_thread_from_sleep_to_hand_over() {
        let mut sim = SimMarks::new();
        assert!(sim.start(7));
        assert!(sim.end(7));
        assert!(sim.take(7));
        // (begun once: a second begin would mark it all)
        assert!(!sim.take(7));
    }

    /// A frame whose start the main thread did not mark (no sleep, the
    /// first once Reflex runs) has no end marked there either: the render
    /// thread marks its whole simulation, as before.
    #[test]
    fn simulation_not_started_is_left_to_the_render_thread() {
        let mut sim = SimMarks::new();
        assert!(!sim.end(3));
        assert!(!sim.take(3));
        // another frame's start is not this one's
        assert!(sim.start(4));
        assert!(!sim.end(3));
        assert!(!sim.take(3));
        assert!(sim.end(4));
        assert!(sim.take(4));
    }

    /// A frame that sleeps twice before its hand-over keeps its first
    /// start; one whose start failed is not ended, its markers the render
    /// thread's.
    #[test]
    fn simulation_start_once_and_cancelled_when_it_failed() {
        let mut sim = SimMarks::new();
        assert!(sim.start(10));
        assert!(!sim.start(10));
        assert!(sim.end(10));
        // marked already: not started again
        assert!(!sim.start(10));
        assert!(sim.start(11));
        sim.cancel(11);
        assert!(!sim.end(11));
        assert!(!sim.take(11));
        assert!(sim.take(10));
    }

    /// Frames handed over before the render thread begins them each keep
    /// their marks, a few deep, taken in any order.
    #[test]
    fn simulation_marks_wait_for_the_render_thread() {
        let mut sim = SimMarks::new();
        for frame in 20..24 {
            assert!(sim.start(frame));
            assert!(sim.end(frame));
        }
        assert!(sim.take(21));
        assert!(sim.take(20));
        assert!(sim.take(23));
        assert!(sim.take(22));
        // a fifth overwrites the oldest still kept
        for frame in 30..35 {
            assert!(sim.start(frame));
            assert!(sim.end(frame));
        }
        assert!(!sim.take(30));
        assert!((31..35).all(|frame| sim.take(frame)));
    }

    /// A new renderer (after a GPU loss) counts its frames from 0 again:
    /// the marks its predecessor left, never begun, are not its frames'.
    #[test]
    fn simulation_marks_of_a_previous_renderer_are_forgotten() {
        let mut sim = SimMarks::new();
        for frame in 0..3 {
            assert!(sim.start(frame));
            assert!(sim.end(frame));
        }
        // frame 2 is never begun, and frame 3 is left started: the device
        // is lost
        assert!(sim.take(0));
        assert!(sim.take(1));
        assert!(sim.start(3));
        // the new renderer's frame 0, then its frames 2 and 3
        assert!(sim.start(0));
        assert!(!sim.end(3));
        assert!(sim.end(0));
        assert!(sim.take(0));
        assert!(!sim.take(2));
        assert!(sim.start(2));
        assert!(sim.end(2));
        assert!(sim.take(2));
        assert!(sim.start(3));
        assert!(sim.end(3));
        assert!(sim.take(3));
    }

    /// Windows' Streamline loads Reflex and PCL for the Reflex setting
    /// alone, and with frame generation whatever it says (frame generation
    /// needs them); neither, DLSS and Ray Reconstruction only.
    #[test]
    fn reflex_loads_without_frame_generation_and_with_it_always() {
        assert_eq!(features_loaded(false, false), 2);
        assert_eq!(features_loaded(false, true), 4);
        assert_eq!(features_loaded(true, false), 5);
        assert_eq!(features_loaded(true, true), 5);
    }

    #[test]
    fn streamlines_no_to_frame_generation_names_what_the_user_can_change() {
        // the codes are sl::Result's (sl_result.h), in its order
        assert_eq!(unavailable_of(4, "eErrorOSDisabledHWS"), U::GpuSchedulingOff);
        assert_eq!(unavailable_of(3, "eErrorOSOutOfDate"), U::WindowsOutOfDate);
        assert_eq!(unavailable_of(2, "eErrorDriverOutOfDate"), U::DriverOutOfDate);
        assert_eq!(unavailable_of(31, "eErrorFeatureMissing"), U::FilesMissing);
        assert_eq!(unavailable_of(34, "eErrorFeatureFailedToLoad"), U::FilesMissing);
        assert_eq!(unavailable_of(7, "eErrorAdapterNotSupported"), U::Card);
        assert_eq!(unavailable_of(32, "eErrorFeatureNotSupported"), U::Card);
        // the rest are named as Streamline answered
        assert_eq!(unavailable_of(14, "eErrorReflexAPI"), U::Other("eErrorReflexAPI"));
    }

    #[test]
    fn a_size_frame_generation_turned_off_at_is_tried_once_more() {
        let since = Instant::now();
        // not before the wait, and only with a time it was turned off at
        assert!(!fg_retry_due(Some(since), false, since));
        assert!(!fg_retry_due(Some(since), false, since + FG_RETRY - Duration::from_millis(1)));
        assert!(!fg_retry_due(None, false, since + FG_RETRY));
        // once the wait is over
        assert!(fg_retry_due(Some(since), false, since + FG_RETRY));
        // never a second time: it stays off there until another size
        assert!(!fg_retry_due(Some(since), true, since + FG_RETRY * 100));
        // a clock read before the time set does not try it
        assert!(!fg_retry_due(Some(since + FG_RETRY), false, since));
    }

    #[test]
    fn the_viewer_and_the_setup_script_name_one_sl_ngx() {
        // a viewer update brings its sl-ngx along only if the script
        // builds the commit the viewer loads
        let script = include_str!("../../../scripts/dlss-setup.sh");
        assert!(script.contains(&format!("\nSL_NGX_COMMIT={SL_NGX_COMMIT}\n")));
    }
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::{Duration, Instant};

    #[test]
    fn a_lock_held_elsewhere_is_given_up_after_the_wait() {
        // the render thread left behind inside a Streamline call holds the
        // lock for good: opening the next device must not wait on it
        let lock = Arc::new(Mutex::new(()));
        let (took, held) = mpsc::channel();
        let (done, release) = mpsc::channel::<()>();
        let other = Arc::clone(&lock);
        let holder = std::thread::spawn(move || {
            let _guard = other.lock();
            let _ = took.send(());
            let _ = release.recv();
        });
        held.recv().expect("the holder took the lock");
        let start = Instant::now();
        assert!(lock_within(&lock, Duration::from_millis(30)).is_none());
        assert!(start.elapsed() >= Duration::from_millis(30));
        let _ = done.send(());
        holder.join().expect("the holder ended");
        // free again: taken at once
        assert!(lock_within(&lock, Duration::ZERO).is_some());
    }

    #[cfg(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64"))))]
    #[test]
    fn only_a_size_that_moved_puts_dlss_off() {
        // a renderer's first size is not a resize; a new one is, until
        // it is asked again unchanged
        let last = std::cell::Cell::new(None);
        assert!(super::resizing((800, 600), &last).is_none());
        assert!(super::resizing((800, 600), &last).is_none());
        let due = super::resizing((801, 600), &last).expect("a new size waits");
        assert!(due > Instant::now());
        assert!(super::resizing((801, 600), &last).is_none());
    }

    #[test]
    fn a_poisoned_lock_is_still_taken() {
        // a thread that panicked holding it left the state as it was,
        // which end() can still release
        let lock = Arc::new(Mutex::new(7));
        let other = Arc::clone(&lock);
        let _ = std::thread::spawn(move || {
            let _guard = other.lock();
            panic!("poison the lock");
        })
        .join();
        assert!(lock.is_poisoned());
        assert_eq!(lock_within(&lock, Duration::ZERO).map(|held| *held), Some(7));
    }

    #[test]
    fn a_refused_start_is_kept_for_its_device_alone() {
        // nothing refused yet, whatever the device
        assert!(!refused(0, 0));
        assert!(!refused(0, 3));
        // refused on the third device opened: kept for it
        assert!(refused(3, 3));
        // a fourth device (a device loss, the headset's) asks again
        assert!(!refused(3, 4));
    }

    #[test]
    fn answers_keep_only_sizes_of_the_running_start() {
        let mut a = Answers::new();
        assert_eq!(a.get(None, &1), None);
        // a size Streamline did not give is asked again
        a.put(1, 1, None);
        assert_eq!(a.get(Some(1), &1), None);
        a.put(1, 1, Some((960, 540)));
        a.put(1, 2, Some((640, 360)));
        assert_eq!(a.get(Some(1), &1), Some((960, 540)));
        assert_eq!(a.get(Some(1), &2), Some((640, 360)));
        // Streamline not running, or started again (a new device): asked again
        assert_eq!(a.get(None, &1), None);
        assert_eq!(a.get(Some(2), &1), None);
        // the new start's answer forgets the old start's
        a.put(2, 1, Some((1280, 720)));
        assert_eq!(a.get(Some(2), &1), Some((1280, 720)));
        assert_eq!(a.get(Some(2), &2), None);
        assert_eq!(a.get(Some(1), &1), None);
    }

    #[test]
    fn an_odd_display_rounds_up_to_the_dlss_minimum() {
        assert_eq!(render_size((3768, 2055), 2.0), (1884, 1028));
        assert_eq!(render_size((918, 1581), 2.0), (459, 791));
        assert_eq!(render_size((3768, 2055), 1.0), (3768, 2055));
        assert_eq!(render_size((1, 1), 3.0), (1, 1));
    }
}

#[cfg(test)]
mod dlss_nr_shader_tests {
    #[test]
    fn dlss_nr_wgsl_parses_validates_and_lowers_to_spirv() {
        let source = include_str!("shaders/dlss_nr.wgsl");
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module)
            .expect("dlss_nr.wgsl should pass naga validation");
        let spv = naga::back::spv::write_vec(&module, &info, &naga::back::spv::Options::default(), None)
            .expect("dlss_nr.wgsl should compile to SPIR-V");
        assert!(!spv.is_empty());
        let entries: Vec<&str> = module.entry_points.iter().map(|e| e.name.as_str()).collect();
        assert!(entries.contains(&"cs_encode"), "missing cs_encode entry point: {entries:?}");
        assert!(entries.contains(&"cs_resolve"), "missing cs_resolve entry point: {entries:?}");
    }
}
