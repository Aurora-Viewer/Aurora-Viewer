// SPDX-License-Identifier: GPL-3.0-or-later
//
// Copyright (C) 2026 Polyhistor Serpente
// Distributed under the GNU General Public License, version 3 or later
// (GPL-3.0-or-later), matching Aurora Viewer. See NOTICE.md.
//
// Third-party interfaces and references used by this integration:
//   - Vulkan NGX Feature 18 lifecycle, parameter names, and forwarder ABI
//     from OptiScaler / OptiScaler_DLSSNR (OptiScaler contributors,
//     Dagherbou, wilsjo2; GPL-3.0):
//       https://github.com/optiscaler/OptiScaler
//       https://github.com/Dagherbou/OptiScaler_DLSSNR
//       https://github.com/wilsjo2/OptiScaler-DLSSNR-PreSR-Multipass
//   - Minimal #[repr(C)] Vulkan ABI struct layout (NVSDK_NGX_Resource_VK)
//     for binary interoperability with the user-supplied nvngx_dlssnr.dll
//     runtime (no NVIDIA header code or binaries are included).

//! Native Vulkan DLSS 5 Neural Rendering (NGX Feature 18) for Windows x86-64.
//!
//! Loaded dynamically from the user's DLSS folder (`%LOCALAPPDATA%\aurora-dlss`
//! or `AURORA_DLSS_DIR`):
//! - `nvngx_dlssnr.dll` (NVIDIA's signed Blackwell Feature 18 runtime)
//! - `nvngx.dll_dlssnr.dll` (forwarder satisfying the snippet's caller-path check)
//!
//! Nothing is linked into Aurora Viewer. Runs post-SR / pre-UI directly inside
//! `Dlss::evaluate`'s Vulkan command buffer. Model parameters rebuild Feature 18
//! after a short settle delay; composition parameters update every frame.

use crate::device_lost::DeviceLost;
use crate::{DlssNrConfig, DlssNrError, DlssNrStatus};
use ash::vk;
use ash::vk::Handle as _;
use std::ffi::{CStr, c_char, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use wgpu::hal::api::Vulkan;
use windows_sys::Win32::Foundation::FreeLibrary;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW};

const FORWARDER_DLL: &str = "nvngx.dll_dlssnr.dll";
const SNIPPET_DLL: &str = "nvngx_dlssnr.dll";
const NGX_SDK_VERSION: i32 = 0x0000_0015;
const NGX_SUCCESS: i32 = 1;
const REBUILD_SETTLE: Duration = Duration::from_millis(250);

/// Device extensions required by `nvngx_dlssnr.dll` on Vulkan (`DlssNr_VkExtensions.h`).
const DEVICE_EXTENSIONS: [&CStr; 4] = [
    c"VK_NVX_binary_import",
    c"VK_NVX_image_view_handle",
    c"VK_KHR_push_descriptor",
    c"VK_KHR_buffer_device_address",
];

// --- NGX Vulkan resource layout (`nvsdk_ngx_defs.h`) -------------------------

#[repr(C)]
struct NgxImageViewInfoVk {
    image_view: vk::ImageView,
    image: vk::Image,
    subresource_range: vk::ImageSubresourceRange,
    format: vk::Format,
    width: u32,
    height: u32,
}

#[repr(C)]
struct NgxResourceVk {
    image_view_info: NgxImageViewInfoVk,
    kind: u32, // 0 = NVSDK_NGX_RESOURCE_VK_TYPE_VK_IMAGEVIEW
    read_write: bool,
}

const _: () = {
    use std::mem::{offset_of, size_of};
    assert!(size_of::<NgxImageViewInfoVk>() == 48);
    assert!(offset_of!(NgxImageViewInfoVk, subresource_range) == 16);
    assert!(offset_of!(NgxImageViewInfoVk, format) == 36);
    assert!(offset_of!(NgxImageViewInfoVk, width) == 40);
    assert!(offset_of!(NgxImageViewInfoVk, height) == 44);
    assert!(size_of::<NgxResourceVk>() == 56);
    assert!(offset_of!(NgxResourceVk, kind) == 48);
    assert!(offset_of!(NgxResourceVk, read_write) == 52);
};

impl NgxResourceVk {
    fn from_view(view: &wgpu::TextureView, adapter: &wgpu::Adapter, read_write: bool) -> Option<Self> {
        let texture = view.texture();
        // Acquire one wgpu-core snatch-lock guard per statement.
        // SAFETY: wgpu Device/Texture/TextureView/Buffer outlive the borrowed Vulkan HAL handle for this expression.
        let image_view = unsafe { view.as_hal::<Vulkan>()?.raw_handle() };
        // SAFETY: wgpu Device/Texture/TextureView/Buffer outlive the borrowed Vulkan HAL handle for this expression.
        let image = unsafe { texture.as_hal::<Vulkan>()?.raw_handle() };
        // SAFETY: wgpu Device/Texture/TextureView/Buffer outlive the borrowed Vulkan HAL handle for this expression.
        let format = unsafe { adapter.as_hal::<Vulkan>()?.texture_format_as_raw(texture.format()) };
        let aspect_mask = if texture.format().has_color_aspect() {
            vk::ImageAspectFlags::COLOR
        } else {
            vk::ImageAspectFlags::DEPTH
        };
        Some(Self {
            image_view_info: NgxImageViewInfoVk {
                image_view,
                image,
                subresource_range: vk::ImageSubresourceRange {
                    aspect_mask,
                    base_mip_level: 0,
                    level_count: 1,
                    base_array_layer: 0,
                    layer_count: 1,
                },
                format,
                width: texture.width(),
                height: texture.height(),
            },
            kind: 0,
            read_write,
        })
    }
}

// --- Forwarder & NGX core FFI ------------------------------------------------

type PfnVkProbe = unsafe extern "C" fn(*const u16) -> i32;
type PfnVkInit = unsafe extern "C" fn(*const u16, *const u16, *mut c_void, *mut c_void, *mut c_void, i32) -> i32;
type PfnVkCreate = unsafe extern "C" fn(*mut c_void, *mut c_void, u32, u32, i32, f32, i32, f32, f32, f32, i32, i32) -> *mut c_void;
type PfnVkEvaluate = unsafe extern "C" fn(
    *mut c_void,
    *mut c_void,
    *mut c_void,
    *mut c_void,
    *mut c_void,
    *mut c_void,
    *mut c_void,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    i32,
    i32,
    f32,
    i32,
    f32,
    f32,
    f32,
    i32,
    f32,
    f32,
) -> i32;
type PfnVkRelease = unsafe extern "C" fn(*mut c_void);
type PfnVkShutdown = unsafe extern "C" fn(*mut c_void) -> i32;
type PfnVkForget = unsafe extern "C" fn();
type PfnSetFloatSlot = unsafe extern "C" fn(i32);
type PfnProbeFloat = unsafe extern "C" fn(*mut c_void, *const c_char, f32, i32);

type PfnNgxAllocParams = unsafe extern "C" fn(*mut *mut c_void) -> i32;
type PfnNgxDestroyParams = unsafe extern "C" fn(*mut c_void) -> i32;

struct Forwarder {
    probe: PfnVkProbe,
    init: PfnVkInit,
    create: PfnVkCreate,
    evaluate: PfnVkEvaluate,
    release: PfnVkRelease,
    shutdown: Option<PfnVkShutdown>,
    forget: Option<PfnVkForget>,
    set_float_slot: Option<PfnSetFloatSlot>,
    probe_float: Option<PfnProbeFloat>,
    snippet_wide: Vec<u16>,
    data_wide: Vec<u16>,
}

// SAFETY: Forwarder holds immutable module/function pointers after load; interior state is synchronized.
unsafe impl Send for Forwarder {}
// SAFETY: Forwarder holds immutable module/function pointers after load; interior state is synchronized.
unsafe impl Sync for Forwarder {}

fn wide_path(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain([0]).collect()
}

// SAFETY: FFI/Vulkan invariants are upheld by caller preconditions, null checks, and device-lost/lifetime guards.
unsafe fn sym<F: Copy>(module: *mut c_void, name: &CStr) -> Option<F> {
    // SAFETY: Module handle is valid for the load scope, symbol names are NUL-terminated, and NGX ABI layout is checked.
    let p = unsafe { GetProcAddress(module, name.as_ptr().cast()) }? as *mut c_void;
    if std::mem::size_of::<F>() != std::mem::size_of::<usize>() {
        return None;
    }
    // SAFETY: Module handle is valid for the load scope, symbol names are NUL-terminated, and NGX ABI layout is checked.
    Some(unsafe { std::mem::transmute_copy(&p) })
}

enum ForwarderLoad {
    Loaded(&'static Forwarder),
    NoFiles,
    Failed,
}

static FORWARDER: Mutex<Option<&'static Forwarder>> = Mutex::new(None);

fn forwarder(dir: &Path) -> ForwarderLoad {
    let mut cached = FORWARDER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(fwd) = *cached {
        return ForwarderLoad::Loaded(fwd);
    }
    let Ok(fwd_path) = std::path::absolute(dir.join(FORWARDER_DLL)) else {
        return ForwarderLoad::NoFiles;
    };
    let Ok(snippet_path) = std::path::absolute(dir.join(SNIPPET_DLL)) else {
        return ForwarderLoad::NoFiles;
    };
    if !fwd_path.is_file() || !snippet_path.is_file() {
        return ForwarderLoad::NoFiles;
    }
    if let Err(why) = crate::dlss_verify::verify_dlss_nr_before_load(&fwd_path, &snippet_path) {
        log::error!("DLSS-NR: refusing to load unverified DLLs: {why}");
        return ForwarderLoad::Failed;
    }
    // SAFETY: FFI/Vulkan invariants are upheld by caller preconditions, null checks, and device-lost/lifetime guards.
    unsafe {
        let fwd_w = wide_path(&fwd_path);
        let handle = LoadLibraryExW(fwd_w.as_ptr(), std::ptr::null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH);
        if handle.is_null() {
            log::error!(
                "DLSS-NR: failed to load {}: {}",
                fwd_path.display(),
                std::io::Error::last_os_error()
            );
            return ForwarderLoad::Failed;
        }
        let (Some(probe), Some(init), Some(create), Some(evaluate), Some(release)) = (
            sym(handle, c"dlssnr_vk_probe"),
            sym(handle, c"dlssnr_vk_init"),
            sym(handle, c"dlssnr_vk_create"),
            sym(handle, c"dlssnr_vk_evaluate_v2"),
            sym(handle, c"dlssnr_vk_release"),
        ) else {
            log::error!("DLSS-NR: {} is missing required Vulkan forwarder exports", fwd_path.display());
            FreeLibrary(handle);
            return ForwarderLoad::Failed;
        };
        let data_dir = std::env::temp_dir().join("aurora-dlss-nr");
        let _ = std::fs::create_dir_all(&data_dir);
        log::info!("DLSS-NR: loaded {} with {}", fwd_path.display(), snippet_path.display());
        let fwd: &'static Forwarder = Box::leak(Box::new(Forwarder {
            probe,
            init,
            create,
            evaluate,
            release,
            shutdown: sym(handle, c"dlssnr_vk_shutdown"),
            forget: sym(handle, c"dlssnr_vk_forget"),
            set_float_slot: sym(handle, c"dlssnr_call_set_float_slot"),
            probe_float: sym(handle, c"dlssnr_call_probe_float"),
            snippet_wide: wide_path(&snippet_path),
            data_wide: wide_path(&data_dir),
        }));
        *cached = Some(fwd);
        ForwarderLoad::Loaded(fwd)
    }
}

// --- Live configuration, env overrides & status ------------------------------

fn env_forced() -> Option<bool> {
    static ON: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let v = std::env::var("AURORA_DLSS_NR").ok()?;
        let v = v.trim();
        (!v.is_empty()).then_some(!matches!(v, "0" | "off" | "false"))
    })
}

fn env_opt_f32(name: &str) -> Option<f32> {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
}

fn env_opt_u8(name: &str) -> Option<u8> {
    std::env::var(name).ok().and_then(|v| v.trim().parse::<u8>().ok())
}

fn env_opt_bool(name: &str) -> Option<bool> {
    let v = std::env::var(name).ok()?;
    let v = v.trim();
    (!v.is_empty()).then_some(!matches!(v, "0" | "off" | "false"))
}

struct EnvOverrides {
    enabled: Option<bool>,
    preset: Option<u8>,
    passes: Option<u8>,
    intensity: Option<f32>,
    style: Option<u8>,
    local_structure: Option<f32>,
    local_tone: Option<f32>,
    skin_structure: Option<f32>,
    auto_mask: Option<bool>,
    transfer_strength: Option<f32>,
    colour_strength: Option<f32>,
    max_ratio: Option<f32>,
    trim: Option<f32>,
    manual_white_point: Option<f32>,
    mv_scale_mul: Option<f32>,
}

fn env_overrides() -> &'static EnvOverrides {
    static ENV: std::sync::OnceLock<EnvOverrides> = std::sync::OnceLock::new();
    ENV.get_or_init(|| EnvOverrides {
        enabled: env_forced(),
        preset: env_opt_u8("AURORA_DLSS_NR_PRESET").map(|v| v.min(2)),
        passes: env_opt_u8("AURORA_DLSS_NR_PASSES").map(|v| v.clamp(1, 3)),
        intensity: env_opt_f32("AURORA_DLSS_NR_INTENSITY").map(|v| v.clamp(0.0, 2.0)),
        style: env_opt_u8("AURORA_DLSS_NR_STYLE").map(|v| v.min(2)),
        local_structure: env_opt_f32("AURORA_DLSS_NR_LOCAL_STRUCTURE").map(|v| v.clamp(0.0, 2.0)),
        local_tone: env_opt_f32("AURORA_DLSS_NR_LOCAL_TONE").map(|v| v.clamp(0.0, 2.0)),
        skin_structure: env_opt_f32("AURORA_DLSS_NR_SKIN_STRUCTURE").map(|v| v.clamp(-1.0, 2.0)),
        auto_mask: env_opt_bool("AURORA_DLSS_NR_AUTO_MASK"),
        transfer_strength: env_opt_f32("AURORA_DLSS_NR_TRANSFER").map(|v| v.clamp(0.0, 2.0)),
        colour_strength: env_opt_f32("AURORA_DLSS_NR_COLOUR").map(|v| v.clamp(0.0, 2.0)),
        max_ratio: env_opt_f32("AURORA_DLSS_NR_MAX_RATIO").map(|v| v.clamp(1.0, 8.0)),
        trim: env_opt_f32("AURORA_DLSS_NR_TRIM").map(|v| v.clamp(0.05, 16.0)),
        manual_white_point: env_opt_f32("AURORA_DLSS_NR_WHITE_POINT").filter(|v| *v > 0.0),
        mv_scale_mul: env_opt_f32("AURORA_DLSS_NR_MV_SCALE"),
    })
}

static LIVE_CFG: Mutex<Option<DlssNrConfig>> = Mutex::new(None);
static STATUS: Mutex<DlssNrStatus> = Mutex::new(DlssNrStatus::Unavailable);
static RETRIES: AtomicU64 = AtomicU64::new(0);

fn set_status(next: DlssNrStatus) {
    let mut s = STATUS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    *s = next;
}

pub(crate) fn set_config(cfg: DlssNrConfig) {
    let mut live = LIVE_CFG.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    *live = Some(cfg);
}

pub(crate) fn wanted(setting: bool) -> bool {
    env_forced().unwrap_or(setting)
}

pub(crate) fn status() -> DlssNrStatus {
    if env_forced() == Some(false) {
        return DlssNrStatus::EnvDisabled;
    }
    let mut s = STATUS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if matches!(*s, DlssNrStatus::Unavailable | DlssNrStatus::NoFiles) {
        if let Some(dir) = super::imp::folder_named() {
            let dir = Path::new(&dir);
            if dir.join(FORWARDER_DLL).is_file() && dir.join(SNIPPET_DLL).is_file() {
                if *s == DlssNrStatus::NoFiles {
                    *s = DlssNrStatus::Idle;
                    RETRIES.fetch_add(1, Ordering::Relaxed);
                }
                return DlssNrStatus::Idle;
            }
        }
        return DlssNrStatus::NoFiles;
    }
    s.clone()
}

pub(crate) fn retry() {
    {
        let mut rt = RUNTIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        rt.failed = false;
    }
    set_status(DlssNrStatus::Idle);
    RETRIES.fetch_add(1, Ordering::Relaxed);
    log::info!("DLSS-NR: trying again, as asked");
}

#[derive(Clone, Copy)]
struct ResolvedConfig {
    enabled: bool,
    preset: u8,
    passes: u8,
    intensity: f32,
    style: u8,
    local_structure: f32,
    local_tone: f32,
    skin_structure: f32,
    auto_mask: bool,
    transfer_strength: f32,
    colour_strength: f32,
    max_ratio: f32,
    trim: f32,
    manual_white_point: Option<f32>,
    mv_scale_mul: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ModelKey {
    preset: u8,
    passes: u8,
    intensity: u32,
    style: u8,
    local_structure: u32,
    local_tone: u32,
    skin_structure: u32,
    auto_mask: bool,
}

impl ResolvedConfig {
    fn model_key(&self) -> ModelKey {
        let skin = if self.skin_structure < 0.0 { -1.0 } else { self.skin_structure };
        ModelKey {
            preset: self.preset,
            passes: self.passes,
            intensity: self.intensity.to_bits(),
            style: self.style,
            local_structure: self.local_structure.to_bits(),
            local_tone: self.local_tone.to_bits(),
            skin_structure: skin.to_bits(),
            auto_mask: self.auto_mask,
        }
    }

    fn ngx_skin_structure(&self) -> f32 {
        if self.skin_structure < 0.0 { -1.0 } else { self.skin_structure }
    }
}

fn effective_config() -> ResolvedConfig {
    let base = LIVE_CFG
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .unwrap_or_default();
    let env = env_overrides();
    let flip = if base.flip_mv { -1.0 } else { 1.0 };
    ResolvedConfig {
        enabled: env.enabled.unwrap_or(base.enabled),
        preset: env.preset.unwrap_or(base.preset).min(2),
        passes: env.passes.unwrap_or(base.passes).clamp(1, 3),
        intensity: env.intensity.unwrap_or(base.intensity).clamp(0.0, 2.0),
        style: env.style.unwrap_or(base.style).min(2),
        local_structure: env.local_structure.unwrap_or(base.local_structure).clamp(0.0, 2.0),
        local_tone: env.local_tone.unwrap_or(base.local_tone).clamp(0.0, 2.0),
        skin_structure: env.skin_structure.unwrap_or(base.skin_structure).clamp(-1.0, 2.0),
        auto_mask: env.auto_mask.unwrap_or(base.auto_mask),
        transfer_strength: env.transfer_strength.unwrap_or(base.transfer_strength).clamp(0.0, 2.0),
        colour_strength: env.colour_strength.unwrap_or(base.colour_strength).clamp(0.0, 2.0),
        max_ratio: env.max_ratio.unwrap_or(base.max_ratio).clamp(1.0, 8.0),
        trim: env.trim.unwrap_or(base.trim).clamp(0.05, 16.0),
        manual_white_point: env.manual_white_point,
        mv_scale_mul: env.mv_scale_mul.unwrap_or(flip),
    }
}

// --- Process-wide Vulkan NGX runtime state -----------------------------------

struct Runtime {
    device: u64,
    params: *mut c_void,
    destroy_params: Option<PfnNgxDestroyParams>,
    float_slot_known: bool,
    failed: bool,
}

// SAFETY: Runtime handles are serialized by the module-level runtime lock before cross-thread use.
unsafe impl Send for Runtime {}

static RUNTIME: Mutex<Runtime> = Mutex::new(Runtime {
    device: 0,
    params: std::ptr::null_mut(),
    destroy_params: None,
    float_slot_known: false,
    failed: false,
});

// SAFETY: Module handle is valid for the load scope, symbol names are NUL-terminated, and NGX ABI layout is checked.
unsafe fn allocate_ngx_params() -> Result<(*mut c_void, Option<PfnNgxDestroyParams>), String> {
    let candidates = ["_nvngx.dll\0", "nvngx.dll\0"];
    let mut module: *mut c_void = std::ptr::null_mut();
    for name in candidates {
        let wide: Vec<u16> = name.encode_utf16().collect();
        // SAFETY: Module handle is valid for the load scope, symbol names are NUL-terminated, and NGX ABI layout is checked.
        let h = unsafe { GetModuleHandleW(wide.as_ptr()) };
        if !h.is_null() {
            module = h;
            break;
        }
    }
    if module.is_null() {
        return Err(String::from("_nvngx.dll is not loaded in this process"));
    }
    // SAFETY: FFI/Vulkan invariants are upheld by caller preconditions, null checks, and device-lost/lifetime guards.
    let alloc: PfnNgxAllocParams = unsafe { sym(module, c"NVSDK_NGX_VULKAN_AllocateParameters") }
        // SAFETY: FFI/Vulkan invariants are upheld by caller preconditions, null checks, and device-lost/lifetime guards.
        .or_else(|| unsafe { sym(module, c"NVSDK_NGX_VULKAN_GetCapabilityParameters") })
        .ok_or("no NVSDK_NGX_VULKAN_AllocateParameters in _nvngx.dll")?;
    // SAFETY: FFI/Vulkan invariants are upheld by caller preconditions, null checks, and device-lost/lifetime guards.
    let destroy: Option<PfnNgxDestroyParams> = unsafe { sym(module, c"NVSDK_NGX_VULKAN_DestroyParameters") };
    let mut params = std::ptr::null_mut();
    // SAFETY: FFI/Vulkan invariants are upheld by caller preconditions, null checks, and device-lost/lifetime guards.
    let r = unsafe { alloc(&mut params) };
    if r != NGX_SUCCESS || params.is_null() {
        return Err(format!("NVSDK_NGX_VULKAN_AllocateParameters failed ({r:#x})"));
    }
    Ok((params, destroy))
}

// SAFETY: Module handle is valid for the load scope, symbol names are NUL-terminated, and NGX ABI layout is checked.
unsafe fn discover_float_slot(fwd: &Forwarder, params: *mut c_void) {
    let (Some(probe), Some(set_slot)) = (fwd.probe_float, fwd.set_float_slot) else {
        return;
    };
    type PfnGetFloat = unsafe extern "C" fn(*mut c_void, *const c_char, *mut f32) -> i32;
    // SAFETY: FFI/Vulkan invariants are upheld by caller preconditions, null checks, and device-lost/lifetime guards.
    let vt = unsafe { *(params as *const *const *mut c_void) };
    // SAFETY: Module handle is valid for the load scope, symbol names are NUL-terminated, and NGX ABI layout is checked.
    let get_float: PfnGetFloat = unsafe { std::mem::transmute(*vt.add(14)) };
    let key = c"DLSSNR.AuroraFloatProbe";
    let expected = 0.375f32;
    for slot in [6, 1, 2, 5, 7, 4, 3, 0] {
        // SAFETY: FFI/Vulkan invariants are upheld by caller preconditions, null checks, and device-lost/lifetime guards.
        unsafe { probe(params, key.as_ptr(), expected, slot) };
        let mut read_back = 0.0f32;
        // SAFETY: FFI/Vulkan invariants are upheld by caller preconditions, null checks, and device-lost/lifetime guards.
        if unsafe { get_float(params, key.as_ptr(), &mut read_back) } == NGX_SUCCESS && read_back == expected {
            // SAFETY: FFI/Vulkan invariants are upheld by caller preconditions, null checks, and device-lost/lifetime guards.
            unsafe { set_slot(slot) };
            log::info!("DLSS-NR: float parameters go through vtable slot {slot}");
            return;
        }
    }
    // SAFETY: FFI/Vulkan invariants are upheld by caller preconditions, null checks, and device-lost/lifetime guards.
    unsafe { set_slot(6) };
    log::warn!("DLSS-NR: float slot probe did not round-trip; defaulting to slot 6");
}

fn ensure_runtime(fwd: &Forwarder, device: &wgpu::Device) -> Result<*mut c_void, String> {
    let mut rt = RUNTIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if rt.failed {
        return Err(String::from("DLSS-NR previously failed on this device"));
    }
    // SAFETY: wgpu Device/Texture/TextureView/Buffer outlive the borrowed Vulkan HAL handle for this expression.
    let hal = unsafe { device.as_hal::<Vulkan>() }.ok_or("not a Vulkan device")?;
    let vk_inst = hal.shared_instance().raw_instance().handle();
    let vk_pd = hal.raw_physical_device();
    let vk_dev = hal.raw_device().handle();
    let dev_raw = vk_dev.as_raw();

    if rt.device != dev_raw {
        if rt.device != 0 {
            if let Some(forget) = fwd.forget {
                // SAFETY: FFI/Vulkan invariants are upheld by caller preconditions, null checks, and device-lost/lifetime guards.
                unsafe { forget() };
            }
            rt.params = std::ptr::null_mut();
            rt.destroy_params = None;
            rt.float_slot_known = false;
        }
        // SAFETY: FFI/Vulkan invariants are upheld by caller preconditions, null checks, and device-lost/lifetime guards.
        let probe = unsafe { (fwd.probe)(fwd.snippet_wide.as_ptr()) };
        if probe != 15 {
            rt.failed = true;
            return Err(format!("nvngx_dlssnr.dll Vulkan surface incomplete (probe {probe})"));
        }
        // SAFETY: FFI/Vulkan invariants are upheld by caller preconditions, null checks, and device-lost/lifetime guards.
        let r = unsafe {
            (fwd.init)(
                fwd.snippet_wide.as_ptr(),
                fwd.data_wide.as_ptr(),
                vk_inst.as_raw() as *mut c_void,
                vk_pd.as_raw() as *mut c_void,
                dev_raw as *mut c_void,
                NGX_SDK_VERSION,
            )
        };
        if r != NGX_SUCCESS {
            rt.failed = true;
            return Err(format!("dlssnr_vk_init failed ({r:#x})"));
        }
        rt.device = dev_raw;
        log::info!("DLSS-NR: initialized Feature 18 on Vulkan device");
    }

    if rt.params.is_null() {
        // SAFETY: Module handle is valid for the load scope, symbol names are NUL-terminated, and NGX ABI layout is checked.
        let (params, destroy) = unsafe { allocate_ngx_params() }?;
        rt.params = params;
        rt.destroy_params = destroy;
    }
    if !rt.float_slot_known {
        // SAFETY: Module handle is valid for the load scope, symbol names are NUL-terminated, and NGX ABI layout is checked.
        unsafe { discover_float_slot(fwd, rt.params) };
        rt.float_slot_known = true;
    }
    Ok(rt.params)
}

/// Device extensions to append in `imp::request_device`.
pub(crate) fn device_extensions(adapter: &wgpu::hal::vulkan::Adapter, wanted: &[&'static CStr]) -> Option<Vec<&'static CStr>> {
    if env_forced() == Some(false) {
        return None;
    }
    let caps = adapter.physical_device_capabilities();
    let extra: Vec<&'static CStr> = DEVICE_EXTENSIONS
        .into_iter()
        .filter(|name| !wanted.contains(name) && caps.supports_extension(name))
        .collect();
    if !extra.is_empty() {
        log::info!("DLSS-NR: requesting Vulkan device extensions: {extra:?}");
    }
    Some(extra)
}

/// Clean shutdown on a live device (called from `imp::end` before `slShutdown`).
pub(crate) fn shutdown_device(device: &wgpu::Device) {
    // Drain submitted work and deferred `on_submitted_work_done` feature releases
    // before acquiring RUNTIME and shutting down NGX.
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    let mut rt = RUNTIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // SAFETY: wgpu Device/Texture/TextureView/Buffer outlive the borrowed Vulkan HAL handle for this expression.
    let dev_raw = unsafe { device.as_hal::<Vulkan>() }
        .map(|h| h.raw_device().handle().as_raw())
        .unwrap_or(0);
    if rt.device == 0 || (dev_raw != 0 && rt.device != dev_raw) {
        return;
    }
    if !rt.params.is_null() {
        if let Some(destroy) = rt.destroy_params {
            // SAFETY: Vulkan/NGX calls are serialized on the owning device/queue and gated on completed work or device-lost state.
            unsafe { destroy(rt.params) };
        }
        rt.params = std::ptr::null_mut();
        rt.destroy_params = None;
    }
    if let Some(fwd) = *FORWARDER.lock().unwrap_or_else(std::sync::PoisonError::into_inner) {
        if let Some(shutdown) = fwd.shutdown {
            // SAFETY: FFI/Vulkan invariants are upheld by caller preconditions, null checks, and device-lost/lifetime guards.
            let _ = unsafe { shutdown(rt.device as *mut c_void) };
        }
        if let Some(forget) = fwd.forget {
            // SAFETY: FFI/Vulkan invariants are upheld by caller preconditions, null checks, and device-lost/lifetime guards.
            unsafe { forget() };
        }
    }
    rt.device = 0;
    rt.float_slot_known = false;
    rt.failed = false;
    set_status(DlssNrStatus::Idle);
}

/// Forget handles after device loss (called from `imp::abandon`).
pub(crate) fn forget_device() {
    let mut rt = RUNTIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(fwd) = *FORWARDER.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
        && let Some(forget) = fwd.forget
    {
        // SAFETY: FFI/Vulkan invariants are upheld by caller preconditions, null checks, and device-lost/lifetime guards.
        unsafe { forget() };
    }
    rt.device = 0;
    rt.params = std::ptr::null_mut();
    rt.destroy_params = None;
    rt.float_slot_known = false;
    rt.failed = false;
    set_status(DlssNrStatus::Idle);
}

// --- WGSL compute pipelines (compiled once to SPIR-V via naga) ---------------

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ShaderParams {
    width: u32,
    height: u32,
    use_exposure: u32,
    _pad: u32,
    white_point: f32,
    trim: f32,
    transfer_strength: f32,
    colour_strength: f32,
    max_ratio: f32,
    _pad1: f32,
    _pad2: f32,
    _pad3: f32,
}

fn compile_spv() -> Result<Vec<u32>, String> {
    let src = include_str!("shaders/dlss_nr.wgsl");
    let module = naga::front::wgsl::parse_str(src).map_err(|e| e.emit_to_string(src))?;
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
        .validate(&module)
        .map_err(|e| format!("{e}"))?;
    naga::back::spv::write_vec(&module, &info, &naga::back::spv::Options::default(), None).map_err(|e| format!("{e}"))
}

struct VkPassObjects {
    vk: ash::Device,
    set_layout: vk::DescriptorSetLayout,
    pipeline_layout: vk::PipelineLayout,
    encode_pipeline: vk::Pipeline,
    resolve_pipeline: vk::Pipeline,
    pool: vk::DescriptorPool,
    encode_set: vk::DescriptorSet,
    resolve_set: vk::DescriptorSet,
    creation_ready: vk::Event,
}

impl VkPassObjects {
    // SAFETY: Caller ensures no in-flight GPU work or descriptor sets still reference these Vulkan objects.
    unsafe fn destroy(self) {
        unsafe {
            self.vk.destroy_event(self.creation_ready, None);
            self.vk.destroy_descriptor_pool(self.pool, None);
            self.vk.destroy_pipeline(self.encode_pipeline, None);
            self.vk.destroy_pipeline(self.resolve_pipeline, None);
            self.vk.destroy_pipeline_layout(self.pipeline_layout, None);
            self.vk.destroy_descriptor_set_layout(self.set_layout, None);
        }
    }
}

// --- Per-Dlss Neural Rendering pass ------------------------------------------

pub(crate) struct Pass {
    fwd: &'static Forwarder,
    device: wgpu::Device,
    device_raw: u64,
    queue: wgpu::Queue,
    lost: DeviceLost,
    display: (u32, u32),
    proxy: wgpu::TextureView,
    answer: wgpu::TextureView,
    scratch: wgpu::TextureView,
    keep: wgpu::TextureView,
    exposure_tex: wgpu::TextureView,
    exposure_buf: wgpu::Buffer,
    dummy: wgpu::TextureView,
    params_buf: wgpu::Buffer,
    vk_objs: Option<VkPassObjects>,
    features: Vec<*mut c_void>,
    built_key: Option<ModelKey>,
    pending_rebuild: Option<(ModelKey, Instant)>,
    creation_pending: bool,
    first_eval: bool,
    failed: bool,
    retry_seen: u64,
    frames: u64,
}

// SAFETY: Pass holds wgpu/Vulkan handles whose lifetimes are managed by device-lost tracking and explicit teardown.
unsafe impl Send for Pass {}

impl Pass {
    pub(crate) fn new(
        dir: &Path,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        lost: &DeviceLost,
        display: (u32, u32),
        output_view: &wgpu::TextureView,
        exposure_buf: &wgpu::Buffer,
    ) -> Option<Self> {
        if env_forced() == Some(false) {
            set_status(DlssNrStatus::EnvDisabled);
            return None;
        }
        let fwd = match forwarder(dir) {
            ForwarderLoad::Loaded(fwd) => fwd,
            ForwarderLoad::NoFiles => {
                set_status(DlssNrStatus::NoFiles);
                return None;
            }
            ForwarderLoad::Failed => {
                set_status(DlssNrStatus::Failed(DlssNrError::DllLoad));
                return None;
            }
        };

        let make_tex = |label, size: (u32, u32), format, usage| {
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
        let rw = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT;
        let ((proxy, answer, scratch, keep, exposure_tex, dummy, params_buf), refused) = crate::gpu_alloc::scoped(device, || {
            (
                make_tex("DLSS-NR proxy", display, wgpu::TextureFormat::Rgba16Float, rw),
                make_tex("DLSS-NR answer", display, wgpu::TextureFormat::Rgba16Float, rw),
                make_tex("DLSS-NR scratch", display, wgpu::TextureFormat::Rgba16Float, rw),
                make_tex("DLSS-NR keep", display, wgpu::TextureFormat::Rgba16Float, rw),
                make_tex(
                    "DLSS-NR exposure",
                    (1, 1),
                    wgpu::TextureFormat::R32Float,
                    wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                ),
                make_tex("DLSS-NR dummy", (1, 1), wgpu::TextureFormat::Rgba16Float, rw),
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("DLSS-NR params"),
                    size: std::mem::size_of::<ShaderParams>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
            )
        });
        if refused {
            log::warn!("DLSS-NR: VRAM refused working textures; running DLSS SR/RR without NR");
            set_status(DlssNrStatus::Failed(DlssNrError::OutOfVideoMemory));
            return None;
        }

        // Clear NR textures once so wgpu tracks them as initialized.
        {
            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("DLSS-NR init clear"),
            });
            for view in [&proxy, &answer, &scratch, &keep, &dummy] {
                enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("DLSS-NR clear"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
            }
            crate::device_lost::submit_tracked(lost, queue, lost.last_frame(), [enc.finish()]);
        }

        let vk_objs = match Self::build_vk_objects(device, output_view, &proxy, &answer, &keep, &exposure_tex, &dummy, &params_buf) {
            Ok(objs) => objs,
            Err(e) => {
                log::error!("DLSS-NR: failed to build Vulkan compute pass: {e}");
                set_status(DlssNrStatus::Failed(DlssNrError::VulkanSetup));
                return None;
            }
        };

        // SAFETY: wgpu Device/Texture/TextureView/Buffer outlive the borrowed Vulkan HAL handle for this expression.
        let device_raw = unsafe { device.as_hal::<Vulkan>() }
            .map(|h| h.raw_device().handle().as_raw())
            .unwrap_or(0);
        set_status(DlssNrStatus::Idle);
        Some(Self {
            fwd,
            device: device.clone(),
            device_raw,
            queue: queue.clone(),
            lost: lost.clone(),
            display,
            proxy,
            answer,
            scratch,
            keep,
            exposure_tex,
            exposure_buf: exposure_buf.clone(),
            dummy,
            params_buf,
            vk_objs: Some(vk_objs),
            features: Vec::new(),
            built_key: None,
            pending_rebuild: None,
            creation_pending: false,
            first_eval: true,
            failed: false,
            retry_seen: RETRIES.load(Ordering::Relaxed),
            frames: 0,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn build_vk_objects(
        device: &wgpu::Device,
        output_view: &wgpu::TextureView,
        proxy: &wgpu::TextureView,
        answer: &wgpu::TextureView,
        keep: &wgpu::TextureView,
        exposure_tex: &wgpu::TextureView,
        dummy: &wgpu::TextureView,
        params_buf: &wgpu::Buffer,
    ) -> Result<VkPassObjects, String> {
        let spv = compile_spv()?;
        // SAFETY: wgpu Device/Texture/TextureView/Buffer outlive the borrowed Vulkan HAL handle for this expression.
        let vk = unsafe { device.as_hal::<Vulkan>() }
            .ok_or("not a Vulkan device")?
            .raw_device()
            .clone();

        // SAFETY: wgpu Device/Texture/TextureView/Buffer outlive the borrowed Vulkan HAL handle for this expression.
        let raw_output = unsafe { output_view.as_hal::<Vulkan>().ok_or("output")?.raw_handle() };
        // SAFETY: wgpu Device/Texture/TextureView/Buffer outlive the borrowed Vulkan HAL handle for this expression.
        let raw_proxy = unsafe { proxy.as_hal::<Vulkan>().ok_or("proxy")?.raw_handle() };
        // SAFETY: wgpu Device/Texture/TextureView/Buffer outlive the borrowed Vulkan HAL handle for this expression.
        let raw_answer = unsafe { answer.as_hal::<Vulkan>().ok_or("answer")?.raw_handle() };
        // SAFETY: wgpu Device/Texture/TextureView/Buffer outlive the borrowed Vulkan HAL handle for this expression.
        let raw_keep = unsafe { keep.as_hal::<Vulkan>().ok_or("keep")?.raw_handle() };
        // SAFETY: wgpu Device/Texture/TextureView/Buffer outlive the borrowed Vulkan HAL handle for this expression.
        let raw_exp = unsafe { exposure_tex.as_hal::<Vulkan>().ok_or("exp")?.raw_handle() };
        // SAFETY: wgpu Device/Texture/TextureView/Buffer outlive the borrowed Vulkan HAL handle for this expression.
        let raw_dummy = unsafe { dummy.as_hal::<Vulkan>().ok_or("dummy")?.raw_handle() };
        // SAFETY: wgpu Device/Texture/TextureView/Buffer outlive the borrowed Vulkan HAL handle for this expression.
        let raw_params = unsafe { params_buf.as_hal::<Vulkan>().ok_or("params")?.raw_handle() };

        struct BuildGuard {
            vk: ash::Device,
            shader: vk::ShaderModule,
            set_layout: vk::DescriptorSetLayout,
            pipeline_layout: vk::PipelineLayout,
            encode_pipeline: vk::Pipeline,
            resolve_pipeline: vk::Pipeline,
            pool: vk::DescriptorPool,
            creation_ready: vk::Event,
        }
        impl Drop for BuildGuard {
            fn drop(&mut self) {
                // SAFETY: FFI/Vulkan invariants are upheld by caller preconditions, null checks, and device-lost/lifetime guards.
                unsafe {
                    if self.creation_ready != vk::Event::null() {
                        self.vk.destroy_event(self.creation_ready, None);
                    }
                    if self.pool != vk::DescriptorPool::null() {
                        self.vk.destroy_descriptor_pool(self.pool, None);
                    }
                    if self.encode_pipeline != vk::Pipeline::null() {
                        self.vk.destroy_pipeline(self.encode_pipeline, None);
                    }
                    if self.resolve_pipeline != vk::Pipeline::null() {
                        self.vk.destroy_pipeline(self.resolve_pipeline, None);
                    }
                    if self.pipeline_layout != vk::PipelineLayout::null() {
                        self.vk.destroy_pipeline_layout(self.pipeline_layout, None);
                    }
                    if self.set_layout != vk::DescriptorSetLayout::null() {
                        self.vk.destroy_descriptor_set_layout(self.set_layout, None);
                    }
                    if self.shader != vk::ShaderModule::null() {
                        self.vk.destroy_shader_module(self.shader, None);
                    }
                }
            }
        }

        let mut g = BuildGuard {
            vk: vk.clone(),
            shader: vk::ShaderModule::null(),
            set_layout: vk::DescriptorSetLayout::null(),
            pipeline_layout: vk::PipelineLayout::null(),
            encode_pipeline: vk::Pipeline::null(),
            resolve_pipeline: vk::Pipeline::null(),
            pool: vk::DescriptorPool::null(),
            creation_ready: vk::Event::null(),
        };

        // SAFETY: FFI/Vulkan invariants are upheld by caller preconditions, null checks, and device-lost/lifetime guards.
        unsafe {
            g.shader = vk
                .create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&spv), None)
                .map_err(|e| format!("create_shader_module: {e}"))?;

            let binding = |i, ty| {
                vk::DescriptorSetLayoutBinding::default()
                    .binding(i)
                    .descriptor_type(ty)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::COMPUTE)
            };
            let bindings = [
                binding(0, vk::DescriptorType::UNIFORM_BUFFER),
                binding(1, vk::DescriptorType::SAMPLED_IMAGE),
                binding(2, vk::DescriptorType::SAMPLED_IMAGE),
                binding(3, vk::DescriptorType::SAMPLED_IMAGE),
                binding(4, vk::DescriptorType::SAMPLED_IMAGE),
                binding(5, vk::DescriptorType::STORAGE_IMAGE),
                binding(6, vk::DescriptorType::STORAGE_IMAGE),
            ];
            g.set_layout = vk
                .create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings), None)
                .map_err(|e| format!("create_descriptor_set_layout: {e}"))?;

            let layouts = [g.set_layout];
            g.pipeline_layout = vk
                .create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&layouts), None)
                .map_err(|e| format!("create_pipeline_layout: {e}"))?;

            let make_stage = |entry: &'static CStr| {
                vk::PipelineShaderStageCreateInfo::default()
                    .stage(vk::ShaderStageFlags::COMPUTE)
                    .module(g.shader)
                    .name(entry)
            };
            let infos = [
                vk::ComputePipelineCreateInfo::default()
                    .stage(make_stage(c"cs_encode"))
                    .layout(g.pipeline_layout),
                vk::ComputePipelineCreateInfo::default()
                    .stage(make_stage(c"cs_resolve"))
                    .layout(g.pipeline_layout),
            ];
            let pipelines = match vk.create_compute_pipelines(vk::PipelineCache::null(), &infos, None) {
                Ok(p) => p,
                Err((partial, e)) => {
                    for p in partial {
                        if p != vk::Pipeline::null() {
                            vk.destroy_pipeline(p, None);
                        }
                    }
                    return Err(format!("create_compute_pipelines: {e}"));
                }
            };
            vk.destroy_shader_module(g.shader, None);
            g.shader = vk::ShaderModule::null();
            g.encode_pipeline = pipelines[0];
            g.resolve_pipeline = pipelines[1];

            let pool_sizes = [
                vk::DescriptorPoolSize::default()
                    .ty(vk::DescriptorType::UNIFORM_BUFFER)
                    .descriptor_count(2),
                vk::DescriptorPoolSize::default()
                    .ty(vk::DescriptorType::SAMPLED_IMAGE)
                    .descriptor_count(8),
                vk::DescriptorPoolSize::default()
                    .ty(vk::DescriptorType::STORAGE_IMAGE)
                    .descriptor_count(4),
            ];
            g.pool = vk
                .create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(2).pool_sizes(&pool_sizes), None)
                .map_err(|e| format!("create_descriptor_pool: {e}"))?;

            let set_layouts = [g.set_layout, g.set_layout];
            let sets = vk
                .allocate_descriptor_sets(
                    &vk::DescriptorSetAllocateInfo::default()
                        .descriptor_pool(g.pool)
                        .set_layouts(&set_layouts),
                )
                .map_err(|e| format!("allocate_descriptor_sets: {e}"))?;
            let (encode_set, resolve_set) = (sets[0], sets[1]);

            let buf_info = [vk::DescriptorBufferInfo::default()
                .buffer(raw_params)
                .offset(0)
                .range(std::mem::size_of::<ShaderParams>() as u64)];
            let img = |view, layout| [vk::DescriptorImageInfo::default().image_view(view).image_layout(layout)];

            let e_src = img(raw_output, vk::ImageLayout::GENERAL);
            let e_dum = img(raw_dummy, vk::ImageLayout::GENERAL);
            let e_exp = img(raw_exp, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
            let e_out = img(raw_proxy, vk::ImageLayout::GENERAL);
            let e_keep = img(raw_keep, vk::ImageLayout::GENERAL);
            let encode_writes = [
                vk::WriteDescriptorSet::default()
                    .dst_set(encode_set)
                    .dst_binding(0)
                    .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                    .buffer_info(&buf_info),
                vk::WriteDescriptorSet::default()
                    .dst_set(encode_set)
                    .dst_binding(1)
                    .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                    .image_info(&e_src),
                vk::WriteDescriptorSet::default()
                    .dst_set(encode_set)
                    .dst_binding(2)
                    .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                    .image_info(&e_dum),
                vk::WriteDescriptorSet::default()
                    .dst_set(encode_set)
                    .dst_binding(3)
                    .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                    .image_info(&e_dum),
                vk::WriteDescriptorSet::default()
                    .dst_set(encode_set)
                    .dst_binding(4)
                    .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                    .image_info(&e_exp),
                vk::WriteDescriptorSet::default()
                    .dst_set(encode_set)
                    .dst_binding(5)
                    .descriptor_type(vk::DescriptorType::STORAGE_IMAGE)
                    .image_info(&e_out),
                vk::WriteDescriptorSet::default()
                    .dst_set(encode_set)
                    .dst_binding(6)
                    .descriptor_type(vk::DescriptorType::STORAGE_IMAGE)
                    .image_info(&e_keep),
            ];
            vk.update_descriptor_sets(&encode_writes, &[]);

            let r_proxy = img(raw_proxy, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
            let r_model = img(raw_answer, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
            let r_keep = img(raw_keep, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
            let r_exp = img(raw_exp, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
            let r_out = img(raw_output, vk::ImageLayout::GENERAL);
            let r_dum = img(raw_dummy, vk::ImageLayout::GENERAL);
            let resolve_writes = [
                vk::WriteDescriptorSet::default()
                    .dst_set(resolve_set)
                    .dst_binding(0)
                    .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                    .buffer_info(&buf_info),
                vk::WriteDescriptorSet::default()
                    .dst_set(resolve_set)
                    .dst_binding(1)
                    .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                    .image_info(&r_proxy),
                vk::WriteDescriptorSet::default()
                    .dst_set(resolve_set)
                    .dst_binding(2)
                    .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                    .image_info(&r_model),
                vk::WriteDescriptorSet::default()
                    .dst_set(resolve_set)
                    .dst_binding(3)
                    .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                    .image_info(&r_keep),
                vk::WriteDescriptorSet::default()
                    .dst_set(resolve_set)
                    .dst_binding(4)
                    .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                    .image_info(&r_exp),
                vk::WriteDescriptorSet::default()
                    .dst_set(resolve_set)
                    .dst_binding(5)
                    .descriptor_type(vk::DescriptorType::STORAGE_IMAGE)
                    .image_info(&r_out),
                vk::WriteDescriptorSet::default()
                    .dst_set(resolve_set)
                    .dst_binding(6)
                    .descriptor_type(vk::DescriptorType::STORAGE_IMAGE)
                    .image_info(&r_dum),
            ];
            vk.update_descriptor_sets(&resolve_writes, &[]);

            g.creation_ready = vk
                .create_event(&vk::EventCreateInfo::default(), None)
                .map_err(|e| format!("create_event: {e}"))?;

            Ok(VkPassObjects {
                vk,
                set_layout: std::mem::replace(&mut g.set_layout, vk::DescriptorSetLayout::null()),
                pipeline_layout: std::mem::replace(&mut g.pipeline_layout, vk::PipelineLayout::null()),
                encode_pipeline: std::mem::replace(&mut g.encode_pipeline, vk::Pipeline::null()),
                resolve_pipeline: std::mem::replace(&mut g.resolve_pipeline, vk::Pipeline::null()),
                pool: std::mem::replace(&mut g.pool, vk::DescriptorPool::null()),
                encode_set,
                resolve_set,
                creation_ready: std::mem::replace(&mut g.creation_ready, vk::Event::null()),
            })
        }
    }

    fn retire_feature(&mut self) {
        if self.features.is_empty() {
            return;
        }
        let fwd = self.fwd;
        let features: Vec<usize> = self.features.drain(..).map(|f| f as usize).collect();
        let device_raw = self.device_raw;
        let lost = self.lost.clone();
        self.built_key = None;
        self.frames = 0;
        self.queue.on_submitted_work_done(move || {
            if lost.get() {
                return;
            }
            let rt = RUNTIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if rt.device != 0 && rt.device == device_raw {
                for f in features {
                    if f != 0 {
                        // SAFETY: FFI/Vulkan invariants are upheld by caller preconditions, null checks, and device-lost/lifetime guards.
                        unsafe { (fwd.release)(f as *mut c_void) };
                    }
                }
            }
        });
    }

    pub(crate) fn rebind(&mut self, exposure_buf: &wgpu::Buffer) {
        self.exposure_buf = exposure_buf.clone();
        self.first_eval = true;
    }

    /// Prepare uniform buffer, exposure copy, and wgpu transitions in `encoder` before `own`.
    pub(crate) fn prepare(&self, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder) {
        let retry_pending = RETRIES.load(Ordering::Relaxed) != self.retry_seen;
        if self.failed && !retry_pending {
            return;
        }
        let cfg = effective_config();
        if !cfg.enabled {
            return;
        }
        let params = ShaderParams {
            width: self.display.0,
            height: self.display.1,
            use_exposure: u32::from(cfg.manual_white_point.is_none()),
            _pad: 0,
            white_point: cfg.manual_white_point.unwrap_or(1.0),
            trim: cfg.trim,
            transfer_strength: cfg.transfer_strength,
            colour_strength: cfg.colour_strength,
            max_ratio: cfg.max_ratio,
            _pad1: 0.0,
            _pad2: 0.0,
            _pad3: 0.0,
        };
        queue.write_buffer(&self.params_buf, 0, bytemuck::bytes_of(&params));
        encoder.copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo {
                buffer: &self.exposure_buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: crate::exposure::STATE_WHOLE_OFFSET,
                    bytes_per_row: None,
                    rows_per_image: None,
                },
            },
            self.exposure_tex.texture().as_image_copy(),
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        encoder.transition_resources(
            std::iter::empty(),
            [
                wgpu::TextureTransition {
                    texture: self.proxy.texture(),
                    selector: None,
                    state: wgpu::TextureUses::STORAGE_READ_WRITE,
                },
                wgpu::TextureTransition {
                    texture: self.answer.texture(),
                    selector: None,
                    state: wgpu::TextureUses::STORAGE_READ_WRITE,
                },
                wgpu::TextureTransition {
                    texture: self.scratch.texture(),
                    selector: None,
                    state: wgpu::TextureUses::STORAGE_READ_WRITE,
                },
                wgpu::TextureTransition {
                    texture: self.keep.texture(),
                    selector: None,
                    state: wgpu::TextureUses::STORAGE_READ_WRITE,
                },
                wgpu::TextureTransition {
                    texture: self.dummy.texture(),
                    selector: None,
                    state: wgpu::TextureUses::STORAGE_READ_WRITE,
                },
                wgpu::TextureTransition {
                    texture: self.exposure_tex.texture(),
                    selector: None,
                    state: wgpu::TextureUses::RESOURCE,
                },
            ]
            .into_iter(),
        );
    }

    /// Record Feature 18 creation (warm-up frame) or Encode -> Feature 18 -> Resolve
    /// right after Streamline's `slEvaluateFeature` into the same `vk::CommandBuffer`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record(
        &mut self,
        cmd: vk::CommandBuffer,
        adapter: &wgpu::Adapter,
        depth: &wgpu::TextureView,
        motion: &wgpu::TextureView,
        render: (u32, u32),
        reset: bool,
    ) {
        if self.lost.get() {
            return;
        }
        // Drain any in-flight Feature 18 creation event before resetting it
        // for a retry or rebuild, so vkResetEvent never races vkCmdSetEvent.
        if self.creation_pending {
            let status = match &self.vk_objs {
                // SAFETY: Vulkan/NGX calls are serialized on the owning device/queue and gated on completed work or device-lost state.
                Some(objs) => unsafe { objs.vk.get_event_status(objs.creation_ready) },
                None => return,
            };
            match status {
                Ok(true) => self.creation_pending = false,
                Ok(false) => return,
                Err(e) => {
                    let msg = format!("creation event failed: {e}");
                    log::error!("DLSS-NR: {msg}");
                    set_status(DlssNrStatus::Failed(DlssNrError::FeatureCreate));
                    self.creation_pending = false;
                    self.failed = true;
                    return;
                }
            }
        }
        let retries = RETRIES.load(Ordering::Relaxed);
        if retries != self.retry_seen {
            self.retry_seen = retries;
            self.failed = false;
            self.first_eval = true;
            self.pending_rebuild = None;
            self.retire_feature();
            if let Some(objs) = &self.vk_objs {
                // SAFETY: FFI/Vulkan invariants are upheld by caller preconditions, null checks, and device-lost/lifetime guards.
                unsafe {
                    let _ = objs.vk.reset_event(objs.creation_ready);
                }
            }
        }
        if self.failed {
            return;
        }
        let cfg = effective_config();
        if !cfg.enabled {
            if !self.first_eval || self.frames > 0 {
                self.first_eval = true;
                self.frames = 0;
                self.pending_rebuild = None;
                set_status(if env_forced() == Some(false) {
                    DlssNrStatus::EnvDisabled
                } else {
                    DlssNrStatus::Idle
                });
            }
            return;
        }

        // Check whether model-creation parameters changed and settled.
        let want_key = cfg.model_key();
        if !self.features.is_empty() {
            if self.built_key != Some(want_key) {
                let now = Instant::now();
                let ready = match self.pending_rebuild {
                    Some((k, since)) if k == want_key => now.duration_since(since) >= REBUILD_SETTLE,
                    _ => {
                        self.pending_rebuild = Some((want_key, now));
                        false
                    }
                };
                if ready {
                    self.pending_rebuild = None;
                    self.retire_feature();
                    self.first_eval = true;
                    if let Some(objs) = &self.vk_objs {
                        // SAFETY: FFI/Vulkan invariants are upheld by caller preconditions, null checks, and device-lost/lifetime guards.
                        unsafe {
                            let _ = objs.vk.reset_event(objs.creation_ready);
                        }
                    }
                }
            } else {
                self.pending_rebuild = None;
            }
        }

        let Some(objs) = &self.vk_objs else {
            return;
        };

        let params = match ensure_runtime(self.fwd, &self.device) {
            Ok(p) => p,
            Err(e) => {
                log::error!("DLSS-NR: disabled: {e}");
                set_status(DlssNrStatus::Failed(DlssNrError::RuntimeInit));
                self.failed = true;
                return;
            }
        };

        if self.features.is_empty() {
            let pass_count = usize::from(cfg.passes.clamp(1, 3));
            let mut created: Vec<*mut c_void> = Vec::with_capacity(pass_count);
            for pass_idx in 0..pass_count {
                // Passes 2+ focus on compounding surface detail (`local_structure`)
                // with `local_tone = 0.0` (matching OptiScaler-F5) so neural
                // shadows/relighting are not re-synthesized on top of Pass 1.
                let pass_local_tone = if pass_idx == 0 { cfg.local_tone } else { 0.0 };
                // SAFETY: FFI/Vulkan invariants are upheld by caller preconditions, null checks, and device-lost/lifetime guards.
                let feature = unsafe {
                    (self.fwd.create)(
                        cmd.as_raw() as *mut c_void,
                        params,
                        self.display.0,
                        self.display.1,
                        i32::from(cfg.preset),
                        cfg.intensity,
                        i32::from(cfg.style),
                        cfg.local_structure,
                        pass_local_tone,
                        cfg.ngx_skin_structure(),
                        i32::from(cfg.auto_mask),
                        1,
                    )
                };
                if feature.is_null() {
                    log::error!(
                        "DLSS-NR: dlssnr_vk_create returned null on pass {}/{}; running DLSS SR/RR without NR",
                        pass_idx + 1,
                        pass_count
                    );
                    self.features = created;
                    self.retire_feature();
                    set_status(DlssNrStatus::Failed(DlssNrError::FeatureCreate));
                    self.failed = true;
                    return;
                }
                created.push(feature);
            }
            self.features = created;
            self.built_key = Some(want_key);
            // SAFETY: FFI/Vulkan invariants are upheld by caller preconditions, null checks, and device-lost/lifetime guards.
            unsafe {
                objs.vk
                    .cmd_set_event(cmd, objs.creation_ready, vk::PipelineStageFlags::ALL_COMMANDS);
            }
            self.creation_pending = true;
            log::info!(
                "DLSS-NR: Feature 18 created at {}x{} ({} pass(es), intensity {:.2}, preset {}, style {})",
                self.display.0,
                self.display.1,
                pass_count,
                cfg.intensity,
                cfg.preset,
                cfg.style
            );
            return;
        }

        let Some(mut proxy_ngx) = NgxResourceVk::from_view(&self.proxy, adapter, false) else {
            return;
        };
        let Some(mut answer_ngx) = NgxResourceVk::from_view(&self.answer, adapter, true) else {
            return;
        };
        let Some(mut scratch_ngx) = NgxResourceVk::from_view(&self.scratch, adapter, true) else {
            return;
        };
        let Some(mut depth_ngx) = NgxResourceVk::from_view(depth, adapter, false) else {
            return;
        };
        let Some(mut motion_ngx) = NgxResourceVk::from_view(motion, adapter, false) else {
            return;
        };

        let img_barrier = |image, old_layout, new_layout, src_access, dst_access| {
            vk::ImageMemoryBarrier::default()
                .old_layout(old_layout)
                .new_layout(new_layout)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(image)
                .subresource_range(vk::ImageSubresourceRange {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    base_mip_level: 0,
                    level_count: 1,
                    base_array_layer: 0,
                    layer_count: 1,
                })
                .src_access_mask(src_access)
                .dst_access_mask(dst_access)
        };
        // SAFETY: wgpu Device/Texture/TextureView/Buffer outlive the borrowed Vulkan HAL handle for this expression.
        let keep_img = match unsafe { self.keep.texture().as_hal::<Vulkan>() } {
            // SAFETY: wgpu Device/Texture/TextureView/Buffer outlive the borrowed Vulkan HAL handle for this expression.
            Some(t) => unsafe { t.raw_handle() },
            None => return,
        };
        let gx = self.display.0.div_ceil(8);
        let gy = self.display.1.div_ceil(8);
        let rw_access = vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE;

        // SAFETY: FFI/Vulkan invariants are upheld by caller preconditions, null checks, and device-lost/lifetime guards.
        unsafe {
            // 1. Make Streamline SR/RR writes to `self.output` visible to Encode.
            let mem = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
                .dst_access_mask(rw_access)];
            objs.vk.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::DependencyFlags::empty(),
                &mem,
                &[],
                &[],
            );

            // 2. Encode: self.output (HDR) -> nr.proxy (sRGB SoftKnee) + nr.keep (untouched HDR).
            objs.vk.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::COMPUTE, objs.encode_pipeline);
            objs.vk.cmd_bind_descriptor_sets(
                cmd,
                vk::PipelineBindPoint::COMPUTE,
                objs.pipeline_layout,
                0,
                &[objs.encode_set],
                &[],
            );
            objs.vk.cmd_dispatch(cmd, gx, gy, 1);

            // 3. Transition proxy & keep -> SHADER_READ_ONLY_OPTIMAL before Feature 18.
            let to_model = [
                img_barrier(
                    proxy_ngx.image_view_info.image,
                    vk::ImageLayout::GENERAL,
                    vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                    vk::AccessFlags::SHADER_WRITE,
                    vk::AccessFlags::SHADER_READ,
                ),
                img_barrier(
                    keep_img,
                    vk::ImageLayout::GENERAL,
                    vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                    vk::AccessFlags::SHADER_WRITE,
                    vk::AccessFlags::SHADER_READ,
                ),
            ];
            objs.vk.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &to_model,
            );

            // 4. Evaluate DLSS 5 Feature 18 (1 to 3 chained passes; `proxy` stays
            //    untouched for Resolve and final output always lands in `answer`).
            let mv_x = self.display.0 as f32 * cfg.mv_scale_mul;
            let mv_y = self.display.1 as f32 * cfg.mv_scale_mul;
            let do_reset = i32::from(reset || self.first_eval);
            let mut run_pass = |pass_idx: usize, feat: *mut c_void, src: &mut NgxResourceVk, dst: &mut NgxResourceVk| -> i32 {
                src.read_write = false;
                dst.read_write = true;
                let pass_local_tone = if pass_idx == 0 { cfg.local_tone } else { 0.0 };
                (self.fwd.evaluate)(
                    cmd.as_raw() as *mut c_void,
                    feat,
                    params,
                    (src as *mut NgxResourceVk).cast(),
                    (&raw mut depth_ngx).cast(),
                    (&raw mut motion_ngx).cast(),
                    (dst as *mut NgxResourceVk).cast(),
                    self.display.0,
                    self.display.1,
                    render.0,
                    render.1,
                    render.0,
                    render.1,
                    0,
                    0,
                    0,
                    0,
                    1,
                    do_reset,
                    cfg.intensity,
                    i32::from(cfg.style),
                    cfg.local_structure,
                    pass_local_tone,
                    cfg.ngx_skin_structure(),
                    i32::from(cfg.auto_mask),
                    mv_x,
                    mv_y,
                )
            };

            let mut answer_in_read = false;
            let eval_res = match self.features.as_slice() {
                [f0] => run_pass(0, *f0, &mut proxy_ngx, &mut answer_ngx),
                [f0, f1] => {
                    let r0 = run_pass(0, *f0, &mut proxy_ngx, &mut scratch_ngx);
                    if r0 != NGX_SUCCESS {
                        r0
                    } else {
                        let b0 = [img_barrier(
                            scratch_ngx.image_view_info.image,
                            vk::ImageLayout::GENERAL,
                            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                            vk::AccessFlags::MEMORY_WRITE,
                            vk::AccessFlags::SHADER_READ,
                        )];
                        objs.vk.cmd_pipeline_barrier(
                            cmd,
                            vk::PipelineStageFlags::ALL_COMMANDS,
                            vk::PipelineStageFlags::ALL_COMMANDS,
                            vk::DependencyFlags::empty(),
                            &[],
                            &[],
                            &b0,
                        );
                        let r1 = run_pass(1, *f1, &mut scratch_ngx, &mut answer_ngx);
                        let b1 = [img_barrier(
                            scratch_ngx.image_view_info.image,
                            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                            vk::ImageLayout::GENERAL,
                            vk::AccessFlags::SHADER_READ,
                            rw_access,
                        )];
                        objs.vk.cmd_pipeline_barrier(
                            cmd,
                            vk::PipelineStageFlags::ALL_COMMANDS,
                            vk::PipelineStageFlags::ALL_COMMANDS,
                            vk::DependencyFlags::empty(),
                            &[],
                            &[],
                            &b1,
                        );
                        r1
                    }
                }
                [f0, f1, f2, ..] => {
                    let r0 = run_pass(0, *f0, &mut proxy_ngx, &mut answer_ngx);
                    if r0 != NGX_SUCCESS {
                        r0
                    } else {
                        let b0 = [img_barrier(
                            answer_ngx.image_view_info.image,
                            vk::ImageLayout::GENERAL,
                            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                            vk::AccessFlags::MEMORY_WRITE,
                            vk::AccessFlags::SHADER_READ,
                        )];
                        objs.vk.cmd_pipeline_barrier(
                            cmd,
                            vk::PipelineStageFlags::ALL_COMMANDS,
                            vk::PipelineStageFlags::ALL_COMMANDS,
                            vk::DependencyFlags::empty(),
                            &[],
                            &[],
                            &b0,
                        );
                        answer_in_read = true;
                        let r1 = run_pass(1, *f1, &mut answer_ngx, &mut scratch_ngx);
                        if r1 != NGX_SUCCESS {
                            r1
                        } else {
                            let b1 = [
                                img_barrier(
                                    scratch_ngx.image_view_info.image,
                                    vk::ImageLayout::GENERAL,
                                    vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                                    vk::AccessFlags::MEMORY_WRITE,
                                    vk::AccessFlags::SHADER_READ,
                                ),
                                img_barrier(
                                    answer_ngx.image_view_info.image,
                                    vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                                    vk::ImageLayout::GENERAL,
                                    vk::AccessFlags::SHADER_READ,
                                    rw_access,
                                ),
                            ];
                            objs.vk.cmd_pipeline_barrier(
                                cmd,
                                vk::PipelineStageFlags::ALL_COMMANDS,
                                vk::PipelineStageFlags::ALL_COMMANDS,
                                vk::DependencyFlags::empty(),
                                &[],
                                &[],
                                &b1,
                            );
                            answer_in_read = false;
                            let r2 = run_pass(2, *f2, &mut scratch_ngx, &mut answer_ngx);
                            let b2 = [img_barrier(
                                scratch_ngx.image_view_info.image,
                                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                                vk::ImageLayout::GENERAL,
                                vk::AccessFlags::SHADER_READ,
                                rw_access,
                            )];
                            objs.vk.cmd_pipeline_barrier(
                                cmd,
                                vk::PipelineStageFlags::ALL_COMMANDS,
                                vk::PipelineStageFlags::ALL_COMMANDS,
                                vk::DependencyFlags::empty(),
                                &[],
                                &[],
                                &b2,
                            );
                            r2
                        }
                    }
                }
                [] => -1,
            };

            if eval_res != NGX_SUCCESS {
                let msg = format!("evaluate failed ({eval_res:#x})");
                log::error!("DLSS-NR: {msg}; disabling NR for this size");
                let mut restore = vec![
                    img_barrier(
                        proxy_ngx.image_view_info.image,
                        vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                        vk::ImageLayout::GENERAL,
                        vk::AccessFlags::SHADER_READ,
                        rw_access,
                    ),
                    img_barrier(
                        keep_img,
                        vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                        vk::ImageLayout::GENERAL,
                        vk::AccessFlags::SHADER_READ,
                        rw_access,
                    ),
                ];
                if answer_in_read {
                    restore.push(img_barrier(
                        answer_ngx.image_view_info.image,
                        vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                        vk::ImageLayout::GENERAL,
                        vk::AccessFlags::SHADER_READ,
                        rw_access,
                    ));
                }
                objs.vk.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::ALL_COMMANDS,
                    vk::PipelineStageFlags::ALL_COMMANDS,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &restore,
                );
                set_status(DlssNrStatus::Failed(DlssNrError::Evaluate));
                self.failed = true;
                return;
            }

            // 5. Transition answer -> SHADER_READ_ONLY_OPTIMAL for Resolve.
            let to_resolve = [img_barrier(
                answer_ngx.image_view_info.image,
                vk::ImageLayout::GENERAL,
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                vk::AccessFlags::MEMORY_WRITE,
                vk::AccessFlags::SHADER_READ,
            )];
            objs.vk.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &to_resolve,
            );

            // 6. Resolve: proxy + answer + keep -> self.output (HDR, GENERAL).
            objs.vk
                .cmd_bind_pipeline(cmd, vk::PipelineBindPoint::COMPUTE, objs.resolve_pipeline);
            objs.vk.cmd_bind_descriptor_sets(
                cmd,
                vk::PipelineBindPoint::COMPUTE,
                objs.pipeline_layout,
                0,
                &[objs.resolve_set],
                &[],
            );
            objs.vk.cmd_dispatch(cmd, gx, gy, 1);

            // 7. Restore proxy, answer, keep back to GENERAL (matching wgpu STORAGE_READ_WRITE).
            let restore = [
                img_barrier(
                    proxy_ngx.image_view_info.image,
                    vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                    vk::ImageLayout::GENERAL,
                    vk::AccessFlags::SHADER_READ,
                    rw_access,
                ),
                img_barrier(
                    answer_ngx.image_view_info.image,
                    vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                    vk::ImageLayout::GENERAL,
                    vk::AccessFlags::SHADER_READ,
                    rw_access,
                ),
                img_barrier(
                    keep_img,
                    vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                    vk::ImageLayout::GENERAL,
                    vk::AccessFlags::SHADER_READ,
                    rw_access,
                ),
            ];
            let out_mem = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                .dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE)];
            objs.vk.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::DependencyFlags::empty(),
                &out_mem,
                &[],
                &restore,
            );
        }

        self.first_eval = false;
        if self.frames == 0 {
            self.frames = 1;
            set_status(DlssNrStatus::Running {
                width: self.display.0,
                height: self.display.1,
            });
            log::info!("DLSS-NR: active at {}x{}", self.display.0, self.display.1);
        }
    }
}

impl Drop for Pass {
    fn drop(&mut self) {
        let fwd = self.fwd;
        let features: Vec<usize> = self.features.drain(..).map(|f| f as usize).collect();
        let device_raw = self.device_raw;
        let vk_objs = self.vk_objs.take();
        let lost = self.lost.clone();
        let held = (
            self.device.clone(),
            self.proxy.clone(),
            self.answer.clone(),
            self.scratch.clone(),
            self.keep.clone(),
            self.exposure_tex.clone(),
            self.dummy.clone(),
            self.params_buf.clone(),
        );
        self.queue.on_submitted_work_done(move || {
            if lost.get() {
                // Leave Vulkan handles undestroyed on a lost device.
                drop(held);
                return;
            }
            if !features.is_empty() {
                let rt = RUNTIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                if rt.device != 0 && rt.device == device_raw {
                    for f in features {
                        if f != 0 {
                            // SAFETY: FFI/Vulkan invariants are upheld by caller preconditions, null checks, and device-lost/lifetime guards.
                            unsafe { (fwd.release)(f as *mut c_void) };
                        }
                    }
                }
            }
            if let Some(objs) = vk_objs {
                // SAFETY: Vulkan/NGX calls are serialized on the owning device/queue and gated on completed work or device-lost state.
                unsafe { objs.destroy() };
            }
            drop(held);
        });
    }
}

/// Lazy owner of [`Pass`] held by `Dlss` on Windows.
///
/// Allocates no working textures or Vulkan pipelines while Neural Rendering is
/// disabled; constructs [`Pass`] on the first enabled frame, retries
/// construction when requested after a failure, and drops [`Pass`] when
/// disabled (which defers releasing GPU resources until submitted work finishes
/// via `Queue::on_submitted_work_done`).
pub(crate) struct Slot {
    dir: std::path::PathBuf,
    device: wgpu::Device,
    queue: wgpu::Queue,
    lost: DeviceLost,
    display: (u32, u32),
    output_view: wgpu::TextureView,
    exposure_buf: wgpu::Buffer,
    pass: Option<Pass>,
    retry_seen: u64,
    construct_failed: bool,
}

impl Slot {
    pub(crate) fn new(
        dir: &Path,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        lost: &DeviceLost,
        display: (u32, u32),
        output_view: &wgpu::TextureView,
        exposure_buf: &wgpu::Buffer,
    ) -> Self {
        Self {
            dir: dir.to_path_buf(),
            device: device.clone(),
            queue: queue.clone(),
            lost: lost.clone(),
            display,
            output_view: output_view.clone(),
            exposure_buf: exposure_buf.clone(),
            pass: None,
            retry_seen: RETRIES.load(Ordering::Relaxed),
            construct_failed: false,
        }
    }

    pub(crate) fn rebind(&mut self, exposure_buf: &wgpu::Buffer) {
        self.exposure_buf = exposure_buf.clone();
        if let Some(pass) = &mut self.pass {
            pass.rebind(exposure_buf);
        }
    }

    pub(crate) fn prepare(&mut self, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder) {
        let retries = RETRIES.load(Ordering::Relaxed);
        if retries != self.retry_seen {
            self.retry_seen = retries;
            self.construct_failed = false;
        }
        let cfg = effective_config();
        if !cfg.enabled {
            if self.pass.take().is_some() {
                set_status(if env_forced() == Some(false) {
                    DlssNrStatus::EnvDisabled
                } else {
                    DlssNrStatus::Idle
                });
            }
            if self.construct_failed {
                self.construct_failed = false;
                set_status(if env_forced() == Some(false) {
                    DlssNrStatus::EnvDisabled
                } else {
                    DlssNrStatus::Unavailable
                });
            }
            return;
        }
        if self.pass.is_none() && !self.construct_failed {
            self.pass = Pass::new(
                &self.dir,
                &self.device,
                &self.queue,
                &self.lost,
                self.display,
                &self.output_view,
                &self.exposure_buf,
            );
            if self.pass.is_none() {
                self.construct_failed = true;
            }
        }
        if let Some(pass) = &self.pass {
            pass.prepare(queue, encoder);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record(
        &mut self,
        cmd: vk::CommandBuffer,
        adapter: &wgpu::Adapter,
        depth: &wgpu::TextureView,
        motion: &wgpu::TextureView,
        render: (u32, u32),
        reset: bool,
    ) {
        if let Some(pass) = &mut self.pass {
            pass.record(cmd, adapter, depth, motion, render, reset);
        }
    }
}

#[cfg(test)]
mod dlss_nr_q4_tests {
    use super::*;

    #[test]
    fn default_config_values_are_finite() {
        let cfg = DlssNrConfig::default();
        assert!(cfg.intensity.is_finite());
        assert!(cfg.local_structure.is_finite());
        assert!(cfg.local_tone.is_finite());
        assert!(cfg.skin_structure.is_finite());
    }

    #[test]
    fn resolved_config_maps_negative_skin_structure_to_auto() {
        let mut resolved = effective_config();
        resolved.skin_structure = -1.0;
        assert_eq!(resolved.ngx_skin_structure().to_bits(), (-1.0_f32).to_bits());
        resolved.skin_structure = -0.25;
        assert_eq!(resolved.ngx_skin_structure().to_bits(), (-1.0_f32).to_bits());
        resolved.skin_structure = 0.0;
        assert_eq!(resolved.ngx_skin_structure().to_bits(), 0.0_f32.to_bits());
        resolved.skin_structure = 1.25;
        assert_eq!(resolved.ngx_skin_structure().to_bits(), 1.25_f32.to_bits());
    }

    #[test]
    fn env_forced_respects_unset_state() {
        // Only assert when unset so developer shells with overrides stay non-flaky.
        if std::env::var_os("AURORA_DLSS_NR").is_none() {
            assert_eq!(env_forced(), None);
        }
    }
}
