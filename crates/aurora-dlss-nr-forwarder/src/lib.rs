// SPDX-License-Identifier: GPL-3.0-or-later
//
// Minimal Vulkan-only forwarder DLL for NVIDIA DLSS 5 Neural Rendering
// (NGX Feature 18).
//
// Exported C ABI and NGX parameter-block forwarding conventions derived from
// OptiScaler / OptiScaler_DLSSNR / OptiScaler-F5-DLSSNR-Multipass
// (Copyright (C) OptiScaler contributors, GPL-3.0-or-later):
//   https://github.com/optiscaler/OptiScaler
//   https://github.com/janblade/OptiScaler-F5-DLSSNR-Multipass
//
// Why this DLL exists:
//   NVIDIA's signed `nvngx_dlssnr.dll` inspects the module path owning its
//   caller's return address and returns `FAIL_PlatformError` unless that path
//   contains `nvngx.dll` (matching the driver core `_nvngx.dll`). Building
//   this crate and installing its output as `nvngx.dll_dlssnr.dll` satisfies
//   that check while keeping the entire forwarder auditable and compiled from
//   source inside the Aurora Viewer workspace.

#![cfg_attr(not(windows), allow(dead_code))]

#[cfg(windows)]
mod windows_impl {
    use std::ffi::{CStr, c_char, c_int, c_uint, c_ulonglong, c_void};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicI32, Ordering};

    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW};

    const NGX_FEATURE_DLSS_NR: c_int = 18;
    const VT_SET_ULL: usize = 0;
    const VT_SET_UINT: usize = 3;

    type PfnSetUll = unsafe extern "C" fn(*mut c_void, *const c_char, c_ulonglong);
    type PfnSetFloat = unsafe extern "C" fn(*mut c_void, *const c_char, f32);
    type PfnSetUInt = unsafe extern "C" fn(*mut c_void, *const c_char, c_uint);

    type PfnNrVkInitExt =
        unsafe extern "C" fn(c_ulonglong, *const u16, *mut c_void, *mut c_void, *mut c_void, c_int, *const c_void) -> c_int;
    type PfnNrVkCreate = unsafe extern "C" fn(*mut c_void, c_int, *const c_void, *mut *mut c_void) -> c_int;
    type PfnNrVkEvaluate = unsafe extern "C" fn(*mut c_void, *const c_void, *const c_void, *mut c_void) -> c_int;
    type PfnNrRelease = unsafe extern "C" fn(*mut c_void) -> c_int;
    type PfnNrVkShutdown1 = unsafe extern "C" fn(*mut c_void) -> c_int;

    #[derive(Default)]
    struct VkSnippet {
        module: *mut c_void,
        init: Option<PfnNrVkInitExt>,
        create: Option<PfnNrVkCreate>,
        evaluate: Option<PfnNrVkEvaluate>,
        release: Option<PfnNrRelease>,
        shutdown: Option<PfnNrVkShutdown1>,
        initialised_device: *mut c_void,
    }

    // SAFETY: Access to `VkSnippet` is serialized behind `VK_SNIPPET` mutex.
    unsafe impl Send for VkSnippet {}

    static VK_SNIPPET: Mutex<VkSnippet> = Mutex::new(VkSnippet {
        module: std::ptr::null_mut(),
        init: None,
        create: None,
        evaluate: None,
        release: None,
        shutdown: None,
        initialised_device: std::ptr::null_mut(),
    });

    static FLOAT_SLOT: AtomicI32 = AtomicI32::new(1);

    /// Prevents LLVM from turning a snippet call into a tail-call `jmp`.
    /// `nvngx_dlssnr.dll` resolves its caller from the return address on the
    /// stack, so this module's frame must remain active across the call.
    #[inline(never)]
    fn keep_frame(result: c_int) -> c_int {
        // SAFETY: `result` is a valid stack local; volatile read forces a
        // materialised return value after the callee returns.
        let v = unsafe { std::ptr::read_volatile(&result) };
        std::hint::black_box(v)
    }

    unsafe fn resolve_sym<F: Copy>(module: *mut c_void, name: &CStr) -> Option<F> {
        // SAFETY: `module` is a live HMODULE and `name` is NUL-terminated ASCII.
        let p = unsafe { GetProcAddress(module, name.as_ptr().cast()) }? as *mut c_void;
        if size_of::<F>() != size_of::<usize>() {
            return None;
        }
        // SAFETY: `F` is a function pointer matching `usize` and `p` is non-null.
        Some(unsafe { std::mem::transmute_copy(&p) })
    }

    unsafe fn ensure_loaded(vk: &mut VkSnippet, snippet_path: *const u16) -> bool {
        if !vk.module.is_null() {
            return vk.create.is_some();
        }
        if snippet_path.is_null() {
            return false;
        }
        // SAFETY: `snippet_path` is a NUL-terminated UTF-16 path provided by the host.
        let module = unsafe { LoadLibraryExW(snippet_path, std::ptr::null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
        if module.is_null() {
            return false;
        }
        vk.module = module;
        // SAFETY: `module` was just loaded successfully and stays loaded for process lifetime.
        unsafe {
            vk.init = resolve_sym(module, c"NVSDK_NGX_VULKAN_Init_Ext");
            vk.create = resolve_sym(module, c"NVSDK_NGX_VULKAN_CreateFeature");
            vk.evaluate = resolve_sym(module, c"NVSDK_NGX_VULKAN_EvaluateFeature");
            vk.release = resolve_sym(module, c"NVSDK_NGX_VULKAN_ReleaseFeature");
            vk.shutdown = resolve_sym(module, c"NVSDK_NGX_VULKAN_Shutdown1");
        }
        vk.create.is_some() && vk.evaluate.is_some()
    }

    unsafe fn set_uint(params: *mut c_void, name: &CStr, value: c_uint) {
        // SAFETY: `params` is a valid NGX parameter block whose vtable slot 3 is `Set(const char*, unsigned int)`.
        unsafe {
            let vt = *params.cast::<*const *mut c_void>();
            let func: PfnSetUInt = std::mem::transmute_copy(&*vt.add(VT_SET_UINT));
            func(params, name.as_ptr(), value);
        }
    }

    unsafe fn set_float(params: *mut c_void, name: &CStr, value: f32) {
        let slot = FLOAT_SLOT.load(Ordering::Relaxed);
        if !(0..8).contains(&slot) {
            return;
        }
        // SAFETY: `params` is a valid NGX parameter block and `slot` was probed by the host.
        unsafe {
            let vt = *params.cast::<*const *mut c_void>();
            let func: PfnSetFloat = std::mem::transmute_copy(&*vt.add(slot as usize));
            func(params, name.as_ptr(), value);
        }
    }

    unsafe fn set_resource_ptr(params: *mut c_void, name: &CStr, value: *mut c_void) {
        // SAFETY: `params` is a valid NGX parameter block whose vtable slot 0 is `Set(const char*, unsigned long long)`.
        unsafe {
            let vt = *params.cast::<*const *mut c_void>();
            let func: PfnSetUll = std::mem::transmute_copy(&*vt.add(VT_SET_ULL));
            func(params, name.as_ptr(), value as usize as c_ulonglong);
        }
    }

    unsafe fn set_automatic_mask(params: *mut c_void, enabled: c_int) {
        // SAFETY: Caller guarantees `params` is a valid NGX parameter block.
        unsafe {
            set_resource_ptr(params, c"DLSSNR.ControlMask", std::ptr::null_mut());
            set_uint(params, c"DLSSNR.UseAutoMask", u32::from(enabled != 0));
        }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn dlssnr_call_set_float_slot(slot: c_int) {
        if (0..8).contains(&slot) {
            FLOAT_SLOT.store(slot, Ordering::Relaxed);
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn dlssnr_call_probe_float(params: *mut c_void, name: *const c_char, value: f32, slot: c_int) {
        if params.is_null() || name.is_null() || !(0..8).contains(&slot) {
            return;
        }
        // SAFETY: Caller passes a valid NGX parameter block, NUL-terminated name, and slot in `0..8`.
        unsafe {
            let vt = *params.cast::<*const *mut c_void>();
            let func: PfnSetFloat = std::mem::transmute_copy(&*vt.add(slot as usize));
            func(params, name, value);
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn dlssnr_vk_probe(snippet_path: *const u16) -> c_int {
        let mut vk = VK_SNIPPET.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // SAFETY: Caller passes a valid NUL-terminated UTF-16 path or null.
        unsafe {
            let _ = ensure_loaded(&mut vk, snippet_path);
        }
        let mut bits = 0;
        if vk.init.is_some() {
            bits |= 1;
        }
        if vk.create.is_some() {
            bits |= 2;
        }
        if vk.evaluate.is_some() {
            bits |= 4;
        }
        if vk.release.is_some() {
            bits |= 8;
        }
        bits
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn dlssnr_vk_init(
        snippet_path: *const u16,
        data_path: *const u16,
        instance: *mut c_void,
        physical_device: *mut c_void,
        device: *mut c_void,
        sdk_version: c_int,
    ) -> c_int {
        let mut vk = VK_SNIPPET.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // SAFETY: Caller passes valid Vulkan handles and NUL-terminated UTF-16 paths.
        unsafe {
            if !ensure_loaded(&mut vk, snippet_path) {
                return -1;
            }
            let Some(init) = vk.init else {
                return -1;
            };
            if !device.is_null() && device == vk.initialised_device {
                return 1;
            }
            let result = keep_frame(init(0, data_path, instance, physical_device, device, sdk_version, std::ptr::null()));
            if result == 1 {
                vk.initialised_device = device;
            }
            result
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn dlssnr_vk_shutdown(device: *mut c_void) -> c_int {
        let mut vk = VK_SNIPPET.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if device.is_null() || device != vk.initialised_device {
            return 0;
        }
        vk.initialised_device = std::ptr::null_mut();
        let Some(shutdown) = vk.shutdown else {
            return 0;
        };
        // SAFETY: `device` matches the live initialised VkDevice.
        keep_frame(unsafe { shutdown(device) })
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn dlssnr_vk_forget() {
        let mut vk = VK_SNIPPET.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        vk.initialised_device = std::ptr::null_mut();
    }

    #[unsafe(no_mangle)]
    #[allow(clippy::too_many_arguments)]
    pub unsafe extern "C" fn dlssnr_vk_create(
        cmd_buffer: *mut c_void,
        capability_params: *mut c_void,
        width: c_uint,
        height: c_uint,
        preset: c_int,
        intensity: f32,
        style: c_int,
        local_structure: f32,
        local_tone: f32,
        skin_structure: f32,
        use_auto_mask: c_int,
        ui_correction: c_int,
    ) -> *mut c_void {
        let create = {
            let vk = VK_SNIPPET.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            vk.create
        };
        let Some(create) = create else {
            return std::ptr::null_mut();
        };
        if cmd_buffer.is_null() || capability_params.is_null() {
            return std::ptr::null_mut();
        }
        // SAFETY: Caller guarantees valid Vulkan command buffer and NGX parameter block.
        unsafe {
            set_uint(capability_params, c"DLSSNR.Enabled", 1);
            set_uint(capability_params, c"DLSSNR.Width", width);
            set_uint(capability_params, c"DLSSNR.Height", height);
            set_uint(capability_params, c"CreationNodeMask", 1);
            set_uint(capability_params, c"VisibilityNodeMask", 1);
            set_uint(capability_params, c"DLSSNR.Hint.Render.Preset", preset as c_uint);
            set_float(capability_params, c"DLSSNR.Intensity", intensity);
            set_uint(capability_params, c"DLSSNR.Style", style as c_uint);
            set_float(capability_params, c"DLSSNR.LocalStructureStrength", local_structure);
            set_float(capability_params, c"DLSSNR.LocalToneStrength", local_tone);
            set_float(capability_params, c"DLSSNR.SkinStructureStrength", skin_structure);
            set_automatic_mask(capability_params, use_auto_mask);
            set_uint(capability_params, c"DLSSNR.UICorrection", ui_correction as c_uint);

            let mut feature: *mut c_void = std::ptr::null_mut();
            let result = keep_frame(create(cmd_buffer, NGX_FEATURE_DLSS_NR, capability_params, &mut feature));
            if result == 1 { feature } else { std::ptr::null_mut() }
        }
    }

    #[unsafe(no_mangle)]
    #[allow(clippy::too_many_arguments)]
    pub unsafe extern "C" fn dlssnr_vk_evaluate_v2(
        cmd_buffer: *mut c_void,
        feature: *mut c_void,
        capability_params: *mut c_void,
        color: *mut c_void,
        depth: *mut c_void,
        motion: *mut c_void,
        output: *mut c_void,
        width: c_uint,
        height: c_uint,
        guide_width: c_uint,
        guide_height: c_uint,
        motion_width: c_uint,
        motion_height: c_uint,
        depth_base_x: c_uint,
        depth_base_y: c_uint,
        motion_base_x: c_uint,
        motion_base_y: c_uint,
        depth_inverted: c_int,
        reset: c_int,
        intensity: f32,
        style: c_int,
        local_structure: f32,
        local_tone: f32,
        skin_structure: f32,
        use_auto_mask: c_int,
        mv_scale_x: f32,
        mv_scale_y: f32,
    ) -> c_int {
        let evaluate = {
            let vk = VK_SNIPPET.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            vk.evaluate
        };
        let Some(evaluate) = evaluate else {
            return -1;
        };
        if feature.is_null() || capability_params.is_null() {
            return -1;
        }
        // SAFETY: Caller guarantees valid Vulkan command buffer, NGX feature handle, parameter block, and resources.
        unsafe {
            set_resource_ptr(capability_params, c"DLSSNR.Color", color);
            set_resource_ptr(capability_params, c"DLSSNR.Depth", depth);
            set_resource_ptr(capability_params, c"DLSSNR.MVec", motion);
            set_resource_ptr(capability_params, c"DLSSNR.Output", output);

            set_uint(capability_params, c"DLSSNR.Enabled", 1);
            set_uint(capability_params, c"DLSSNR.Width", width);
            set_uint(capability_params, c"DLSSNR.Height", height);
            set_uint(capability_params, c"DLSSNR.DepthInverted", depth_inverted as c_uint);
            set_uint(capability_params, c"DLSSNR.Reset", reset as c_uint);

            set_uint(capability_params, c"DLSSNR.ColorSubrectBaseX", 0);
            set_uint(capability_params, c"DLSSNR.ColorSubrectBaseY", 0);
            set_uint(capability_params, c"DLSSNR.ColorSubrectWidth", width);
            set_uint(capability_params, c"DLSSNR.ColorSubrectHeight", height);
            set_uint(capability_params, c"DLSSNR.OutputSubrectBaseX", 0);
            set_uint(capability_params, c"DLSSNR.OutputSubrectBaseY", 0);
            set_uint(capability_params, c"DLSSNR.OutputSubrectWidth", width);
            set_uint(capability_params, c"DLSSNR.OutputSubrectHeight", height);
            set_uint(capability_params, c"DLSSNR.DepthSubrectBaseX", depth_base_x);
            set_uint(capability_params, c"DLSSNR.DepthSubrectBaseY", depth_base_y);
            set_uint(capability_params, c"DLSSNR.DepthSubrectWidth", guide_width);
            set_uint(capability_params, c"DLSSNR.DepthSubrectHeight", guide_height);
            set_uint(capability_params, c"DLSSNR.MVecSubrectBaseX", motion_base_x);
            set_uint(capability_params, c"DLSSNR.MVecSubrectBaseY", motion_base_y);
            set_uint(capability_params, c"DLSSNR.MVecSubrectWidth", motion_width);
            set_uint(capability_params, c"DLSSNR.MVecSubrectHeight", motion_height);

            set_float(capability_params, c"DLSSNR.MVecScaleX", mv_scale_x);
            set_float(capability_params, c"DLSSNR.MVecScaleY", mv_scale_y);

            set_float(capability_params, c"DLSSNR.Intensity", intensity);
            set_uint(capability_params, c"DLSSNR.Style", style as c_uint);
            set_float(capability_params, c"DLSSNR.LocalStructureStrength", local_structure);
            set_float(capability_params, c"DLSSNR.LocalToneStrength", local_tone);
            set_float(capability_params, c"DLSSNR.SkinStructureStrength", skin_structure);
            set_automatic_mask(capability_params, use_auto_mask);

            keep_frame(evaluate(cmd_buffer, feature, capability_params, std::ptr::null_mut()))
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn dlssnr_vk_release(feature: *mut c_void) {
        let release = {
            let vk = VK_SNIPPET.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            vk.release
        };
        if let Some(release) = release
            && !feature.is_null()
        {
            // SAFETY: `feature` is a live NGX feature handle created by `dlssnr_vk_create`.
            let _ = keep_frame(unsafe { release(feature) });
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn float_slot_rejects_out_of_range() {
            dlssnr_call_set_float_slot(2);
            assert_eq!(FLOAT_SLOT.load(Ordering::Relaxed), 2);
            dlssnr_call_set_float_slot(-1);
            dlssnr_call_set_float_slot(99);
            assert_eq!(FLOAT_SLOT.load(Ordering::Relaxed), 2);
        }

        #[test]
        fn probe_null_returns_zero() {
            // SAFETY: Null path is explicitly handled and returns 0.
            assert_eq!(unsafe { dlssnr_vk_probe(std::ptr::null()) }, 0);
        }
    }
}
