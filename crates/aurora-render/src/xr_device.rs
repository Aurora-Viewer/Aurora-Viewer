//! OpenXR-compatible Vulkan bootstrap for the Linux/Windows viewer experiment.
//! Instance/device creation follows openxrs/examples/vulkan.rs (MIT/Apache-2.0).
//! HAL owns the imported graphics handles; ash clones only borrow their dispatch tables.
use ash::{vk, vk::Handle};
use openxr as xr;
use wgpu::hal;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub(crate) struct Graphics {
    pub instance: wgpu::Instance,
    xr: xr::Instance,
    system: xr::SystemId,
    vk_entry: ash::Entry,
    raw_instance: ash::Instance,
    physical: vk::PhysicalDevice,
    /// The instance carries the DLSS extensions (a build with DLSS whose
    /// files are set up, dlss.rs): the device is then asked for DLSS's too.
    with_dlss: bool,
}
/// The OpenXR loader: built in on Windows (the `static` feature), the
/// distribution's on Linux, which its runtimes install (or direct Khronos
/// runtime manifest negotiation when `libopenxr_loader.so.1` is absent, such
/// as inside Steam Linux Runtime containers on Steam Frame).
fn entry() -> Result<xr::Entry> {
    #[cfg(feature = "xr-static-loader")]
    return Ok(xr::Entry::linked(&())?);
    #[cfg(not(feature = "xr-static-loader"))]
    {
        // 1. Standard system OpenXR loader.
        // SAFETY: openxr's checked loading of the system loader library.
        if let Ok(entry) = unsafe { xr::Entry::load(&()) } {
            return Ok(entry);
        }

        // 2. Linux fallback: probe AURORA_OPENXR_LOADER, standard loader paths,
        // or negotiate directly with the active OpenXR runtime manifest.
        #[cfg(target_os = "linux")]
        {
            for candidate in linux_loader_candidates() {
                if !candidate.exists() {
                    continue;
                }
                // SAFETY: openxr's checked loading of a candidate OpenXR loader library.
                match unsafe { xr::Entry::load_from(&candidate, &()) } {
                    Ok(entry) => {
                        log::info!("Loaded OpenXR loader from {}", candidate.display());
                        return Ok(entry);
                    }
                    Err(err) => {
                        log::debug!("Candidate OpenXR loader {} failed: {err}", candidate.display());
                    }
                }
            }
            return negotiate_linux_openxr_runtime();
        }

        #[cfg(windows)]
        {
            for candidate in windows_loader_candidates() {
                if !candidate.exists() {
                    continue;
                }
                // SAFETY: openxr's checked loading of a candidate OpenXR loader library.
                match unsafe { xr::Entry::load_from(&candidate, &()) } {
                    Ok(entry) => {
                        log::info!("Loaded OpenXR loader from {}", candidate.display());
                        return Ok(entry);
                    }
                    Err(err) => {
                        log::debug!("Candidate OpenXR loader {} failed: {err}", candidate.display());
                    }
                }
            }
            // SAFETY: openxr's checked loading of the system loader library.
            return Ok(unsafe { xr::Entry::load(&())? });
        }

        #[cfg(not(any(target_os = "linux", windows)))]
        {
            // SAFETY: openxr's checked loading of the system loader library.
            Ok(unsafe { xr::Entry::load(&())? })
        }
    }
}

#[cfg(all(windows, not(feature = "xr-static-loader")))]
fn windows_loader_candidates() -> Vec<std::path::PathBuf> {
    use std::path::PathBuf;
    let mut paths = Vec::new();
    let push_unique = |list: &mut Vec<PathBuf>, p: PathBuf| {
        if !list.contains(&p) {
            list.push(p);
        }
    };
    if let Some(env_loader) = std::env::var_os("AURORA_OPENXR_LOADER")
        && !env_loader.is_empty()
    {
        push_unique(&mut paths, PathBuf::from(env_loader));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        push_unique(&mut paths, dir.join("openxr_loader.dll"));
    }
    if let Some(rt_json) = std::env::var_os("XR_RUNTIME_JSON")
        && !rt_json.is_empty()
        && let Some(parent) = PathBuf::from(rt_json).parent()
    {
        push_unique(&mut paths, parent.join("bin").join("win64").join("openxr_loader.dll"));
        push_unique(&mut paths, parent.join("openxr_loader.dll"));
    }
    for var in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Some(base) = std::env::var_os(var)
            && !base.is_empty()
        {
            push_unique(
                &mut paths,
                PathBuf::from(&base).join("Steam/steamapps/common/SteamVR/bin/win64/openxr_loader.dll"),
            );
            push_unique(
                &mut paths,
                PathBuf::from(base).join("Oculus/Support/oculus-runtime/openxr_loader.dll"),
            );
        }
    }
    push_unique(
        &mut paths,
        PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\SteamVR\bin\win64\openxr_loader.dll"),
    );
    push_unique(
        &mut paths,
        PathBuf::from(r"C:\Program Files\Steam\steamapps\common\SteamVR\bin\win64\openxr_loader.dll"),
    );
    push_unique(
        &mut paths,
        PathBuf::from(r"C:\Program Files\Oculus\Support\oculus-runtime\openxr_loader.dll"),
    );
    paths
}

#[cfg(all(target_os = "linux", not(feature = "xr-static-loader")))]
static OPENXR_RUNTIME_LIBS: std::sync::Mutex<Vec<libloading::Library>> = std::sync::Mutex::new(Vec::new());

#[cfg(all(target_os = "linux", not(feature = "xr-static-loader")))]
fn linux_loader_candidates() -> Vec<std::path::PathBuf> {
    use std::path::PathBuf;
    let mut paths = Vec::new();
    if let Some(env_loader) = std::env::var_os("AURORA_OPENXR_LOADER")
        && !env_loader.is_empty()
    {
        paths.push(PathBuf::from(env_loader));
    }
    let names = ["libopenxr_loader.so.1", "libopenxr_loader.so"];
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        for name in names {
            paths.push(dir.join(name));
        }
    }
    for dir in [
        "/usr/lib",
        "/usr/lib/aarch64-linux-gnu",
        "/usr/lib64",
        "/run/host/usr/lib",
        "/run/host/usr/lib/aarch64-linux-gnu",
        "/opt/steamvr/bin/linuxarm64",
        "/run/host/opt/steamvr/bin/linuxarm64",
    ] {
        for name in names {
            paths.push(PathBuf::from(dir).join(name));
        }
    }
    paths
}

#[cfg(all(target_os = "linux", not(feature = "xr-static-loader")))]
fn negotiate_linux_openxr_runtime() -> Result<xr::Entry> {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};

    use serde::Deserialize;

    #[derive(Debug, Deserialize)]
    struct RuntimeManifest {
        runtime: RuntimeManifestEntry,
    }

    #[derive(Debug, Deserialize)]
    struct RuntimeManifestEntry {
        library_path: String,
        #[serde(default)]
        functions: HashMap<String, String>,
    }

    // Khronos OpenXR Loader-Runtime Interface structs (openxr_loader_negotiation.h)
    const XR_LOADER_INTERFACE_STRUCT_LOADER_INFO: i32 = 1;
    const XR_LOADER_INTERFACE_STRUCT_RUNTIME_REQUEST: i32 = 3;
    const XR_LOADER_INFO_STRUCT_VERSION: u32 = 1;
    const XR_RUNTIME_INFO_STRUCT_VERSION: u32 = 1;

    #[repr(C)]
    struct XrNegotiateLoaderInfo {
        struct_type: i32,
        struct_version: u32,
        struct_size: usize,
        min_interface_version: u32,
        max_interface_version: u32,
        min_api_version: u64,
        max_api_version: u64,
    }

    #[repr(C)]
    struct XrNegotiateRuntimeRequest {
        struct_type: i32,
        struct_version: u32,
        struct_size: usize,
        runtime_interface_version: u32,
        runtime_api_version: u64,
        get_instance_proc_addr: Option<xr::sys::pfn::GetInstanceProcAddr>,
    }

    type NegotiateFn = unsafe extern "C" fn(
        loader_info: *const XrNegotiateLoaderInfo,
        runtime_request: *mut XrNegotiateRuntimeRequest,
    ) -> xr::sys::Result;

    let mut manifest_candidates: Vec<PathBuf> = Vec::new();
    if let Ok(env_json) = std::env::var("XR_RUNTIME_JSON")
        && !env_json.trim().is_empty()
    {
        manifest_candidates.push(PathBuf::from(env_json));
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
        && !xdg.trim().is_empty()
    {
        manifest_candidates.push(PathBuf::from(xdg).join("openxr/1/active_runtime.json"));
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        let h = PathBuf::from(&home);
        manifest_candidates.push(h.join(".config/openxr/1/active_runtime.json"));
        manifest_candidates.push(h.join(".local/share/Steam/steamapps/common/SteamVR/steamxr_linuxarm64.json"));
    }
    for sys_path in [
        "/etc/xdg/openxr/1/active_runtime.json",
        "/run/host/etc/xdg/openxr/1/active_runtime.json",
        "/opt/steamvr/steamxr_linuxarm64.json",
        "/run/host/opt/steamvr/steamxr_linuxarm64.json",
        "/usr/share/openxr/1/active_runtime.json",
        "/run/host/usr/share/openxr/1/active_runtime.json",
    ] {
        manifest_candidates.push(PathBuf::from(sys_path));
    }

    let mut tried = Vec::new();
    for manifest_path in manifest_candidates {
        if !manifest_path.is_file() {
            continue;
        }
        let raw = match std::fs::read_to_string(&manifest_path) {
            Ok(s) => s,
            Err(e) => {
                tried.push(format!("{}: read error ({e})", manifest_path.display()));
                continue;
            }
        };
        let parsed: RuntimeManifest = match serde_json::from_str(&raw) {
            Ok(m) => m,
            Err(e) => {
                tried.push(format!("{}: JSON parse error ({e})", manifest_path.display()));
                continue;
            }
        };

        let lib_path_raw = Path::new(&parsed.runtime.library_path);
        let mut lib_candidates = Vec::new();
        if lib_path_raw.is_absolute() {
            lib_candidates.push(lib_path_raw.to_path_buf());
            if let Ok(stripped) = lib_path_raw.strip_prefix("/") {
                lib_candidates.push(PathBuf::from("/run/host").join(stripped));
            }
        } else {
            let real_manifest = std::fs::canonicalize(&manifest_path).unwrap_or_else(|_| manifest_path.clone());
            if let Some(parent) = real_manifest.parent() {
                lib_candidates.push(parent.join(lib_path_raw));
            }
        }

        let is_bare_filename = !lib_path_raw.is_absolute() && lib_path_raw.components().count() == 1;
        let lib_path = match lib_candidates.into_iter().find(|p| p.exists()) {
            Some(p) => p,
            None if is_bare_filename => lib_path_raw.to_path_buf(),
            None => {
                tried.push(format!(
                    "{}: runtime library '{}' not found",
                    manifest_path.display(),
                    parsed.runtime.library_path
                ));
                continue;
            }
        };

        // SAFETY: dlopen of an OpenXR runtime shared library discovered from an
        // OpenXR runtime manifest; the handle is kept alive in OPENXR_RUNTIME_LIBS.
        let lib = match unsafe { libloading::Library::new(&lib_path) } {
            Ok(l) => l,
            Err(e) => {
                tried.push(format!("{}: dlopen failed ({e})", lib_path.display()));
                continue;
            }
        };

        let sym_name = parsed
            .runtime
            .functions
            .get("xrNegotiateLoaderRuntimeInterface")
            .map(String::as_str)
            .unwrap_or("xrNegotiateLoaderRuntimeInterface");
        let mut sym_c = sym_name.as_bytes().to_vec();
        sym_c.push(0);

        // SAFETY: symbol lookup on the just-opened OpenXR runtime library using
        // the Khronos-specified xrNegotiateLoaderRuntimeInterface signature.
        let negotiate: NegotiateFn = match unsafe { lib.get::<NegotiateFn>(sym_c.as_slice()) } {
            Ok(f) => *f,
            Err(e) => {
                tried.push(format!("{}: missing symbol '{sym_name}' ({e})", lib_path.display()));
                continue;
            }
        };

        let loader_info = XrNegotiateLoaderInfo {
            struct_type: XR_LOADER_INTERFACE_STRUCT_LOADER_INFO,
            struct_version: XR_LOADER_INFO_STRUCT_VERSION,
            struct_size: std::mem::size_of::<XrNegotiateLoaderInfo>(),
            min_interface_version: 1,
            max_interface_version: 1,
            min_api_version: xr::Version::new(1, 0, 0).into_raw(),
            max_api_version: xr::Version::new(1, 1, 0x3ff).into_raw(),
        };
        let mut request = XrNegotiateRuntimeRequest {
            struct_type: XR_LOADER_INTERFACE_STRUCT_RUNTIME_REQUEST,
            struct_version: XR_RUNTIME_INFO_STRUCT_VERSION,
            struct_size: std::mem::size_of::<XrNegotiateRuntimeRequest>(),
            runtime_interface_version: 0,
            runtime_api_version: 0,
            get_instance_proc_addr: None,
        };

        // SAFETY: valid loader_info and mutable request pointers following the
        // Khronos OpenXR loader-runtime negotiation ABI.
        let res = unsafe { negotiate(&loader_info, &mut request) };
        if res != xr::sys::Result::SUCCESS {
            tried.push(format!(
                "{}: xrNegotiateLoaderRuntimeInterface returned {res:?}",
                lib_path.display()
            ));
            continue;
        }
        let Some(gipa) = request.get_instance_proc_addr else {
            tried.push(format!(
                "{}: runtime returned null xrGetInstanceProcAddr",
                lib_path.display()
            ));
            continue;
        };

        log::info!(
            "Negotiated OpenXR runtime directly via {} -> {} (interface v{}, API {})",
            manifest_path.display(),
            lib_path.display(),
            request.runtime_interface_version,
            xr::Version::from_raw(request.runtime_api_version)
        );

        // SAFETY: gipa was returned by xrNegotiateLoaderRuntimeInterface and the
        // library handle is retained in OPENXR_RUNTIME_LIBS for process lifetime.
        let entry = unsafe { xr::Entry::from_get_instance_proc_addr(gipa, &()) }?;
        if let Ok(mut guard) = OPENXR_RUNTIME_LIBS.lock() {
            guard.push(lib);
        } else {
            std::mem::forget(lib);
        }
        return Ok(entry);
    }

    Err(format!(
        "Could not locate libopenxr_loader.so.1 or negotiate an active OpenXR runtime manifest ({:?})",
        tried
    )
    .into())
}

/// Whether the active OpenXR runtime has a headset now (instance and
/// system only, no session): when VR was unavailable at startup because the
/// headset was not connected yet, a restart can then bring it.
pub fn headset_ready() -> bool {
    let probe = || -> Result<()> {
        let entry = entry()?;
        if !entry.enumerate_extensions()?.khr_vulkan_enable2 {
            return Err("XR_KHR_vulkan_enable2 unavailable".into());
        }
        let mut extensions = xr::ExtensionSet::default();
        extensions.khr_vulkan_enable2 = true;
        let xr = entry.create_instance(
            &xr::ApplicationInfo {
                application_name: "Aurora headset probe",
                application_version: 0,
                engine_name: "Aurora",
                engine_version: 0,
                api_version: xr::Version::new(1, 0, 0),
            },
            &extensions,
            &[],
            &(),
        )?;
        xr.system(xr::FormFactor::HEAD_MOUNTED_DISPLAY)?;
        Ok(())
    };
    match probe() {
        Ok(()) => true,
        Err(e) => {
            log::info!("OpenXR headset probe: {e}");
            false
        }
    }
}

impl Graphics {
    pub fn binding(&self) -> (xr::Instance, xr::SystemId) {
        (self.xr.clone(), self.system)
    }
    pub fn new(flags: wgpu::InstanceFlags) -> Result<Self> {
        // The Khronos loader is linked in (the `static` feature): it finds the
        // runtime the system has active, with nothing installed beside the exe.
        let entry = entry()?;
        let available = entry.enumerate_extensions()?;
        if !available.khr_vulkan_enable2 {
            return Err("XR_KHR_vulkan_enable2 unavailable".into());
        }
        let mut extensions = xr::ExtensionSet::default();
        extensions.khr_vulkan_enable2 = true;
        if available.meta_touch_controller_plus {
            extensions.meta_touch_controller_plus = true;
        }
        if available.fb_touch_controller_pro {
            extensions.fb_touch_controller_pro = true;
        }
        if available.khr_generic_controller {
            extensions.khr_generic_controller = true;
        }
        if available.ext_hand_tracking {
            extensions.ext_hand_tracking = true;
        }
        let frame_ext = b"XR_VALVE_frame_controller_interaction";
        let frame_ext_nul = b"XR_VALVE_frame_controller_interaction\0";
        if let Some(ext) = available
            .other
            .iter()
            .find(|ext| ext.as_slice() == frame_ext || ext.as_slice() == frame_ext_nul)
        {
            extensions.other.push(ext.clone());
        }
        log::info!(
            "OpenXR controller extensions: touch_plus={}, touch_pro={}, generic={}, hand_tracking={}, frame={}",
            extensions.meta_touch_controller_plus,
            extensions.fb_touch_controller_pro,
            extensions.khr_generic_controller,
            extensions.ext_hand_tracking,
            !extensions.other.is_empty(),
        );
        let app_info = xr::ApplicationInfo {
            application_name: "Aurora Vulkan interoperability",
            application_version: 0,
            engine_name: "Aurora experiment",
            engine_version: 0,
            api_version: xr::Version::new(1, 0, 0),
        };
        let has_optional_ctrl_exts = extensions.meta_touch_controller_plus
            || extensions.fb_touch_controller_pro
            || extensions.khr_generic_controller
            || extensions.ext_hand_tracking
            || !extensions.other.is_empty();
        let xr = match entry.create_instance(&app_info, &extensions, &[], &()) {
            Ok(inst) => inst,
            Err(_) if has_optional_ctrl_exts => {
                let mut minimal = xr::ExtensionSet::default();
                minimal.khr_vulkan_enable2 = true;
                entry.create_instance(&app_info, &minimal, &[], &())?
            }
            Err(e) => return Err(e.into()),
        };
        // Only for the log: a runtime that cannot say its name still works.
        match xr.properties() {
            Ok(properties) => log::info!("OpenXR runtime loaded: {}", runtime_class(&properties.runtime_name)),
            Err(e) => {
                log::info!("OpenXR runtime name unavailable: {e}");
                log::info!("OpenXR runtime loaded: other OpenXR runtime");
            }
        }
        let system = xr.system(xr::FormFactor::HEAD_MOUNTED_DISPLAY)?;
        let requirements = xr.graphics_requirements::<xr::Vulkan>(system)?;
        let api = vk::API_VERSION_1_3;
        if requirements.min_api_version_supported > xr::Version::new(1, 3, 0) {
            return Err("Runtime requires newer Vulkan than this experiment".into());
        }
        // Windows, with DLSS set up: Streamline's interposer as the loader,
        // so that it sees the instance and device made (dlss.rs)
        #[cfg(windows)]
        let interposer = crate::dlss::xr_entry();
        #[cfg(not(windows))]
        let interposer: Option<ash::Entry> = None;
        let through_streamline = interposer.is_some();
        let vk_entry = match interposer {
            Some(entry) => entry,
            // SAFETY: ash loads the system Vulkan loader; all handles below belong to it.
            None => unsafe { ash::Entry::load()? },
        };
        let instance_extensions = hal::vulkan::Instance::desired_extensions(&vk_entry, api, flags)?;
        // Streamline's too, when DLSS is set up, so that DLSS draws in the headset
        // as on the desktop (dlss.rs); wgpu-hal is told only of its own
        let dlss_extensions = crate::dlss::xr_instance_extensions(&vk_entry);
        let with_dlss = dlss_extensions.is_some();
        let mut enabled = instance_extensions.clone();
        for name in dlss_extensions.into_iter().flatten() {
            if !enabled.contains(&name) {
                enabled.push(name);
            }
        }
        // the validation layer when AURORA_GPU_VALIDATION asks for it, as
        // wgpu-hal adds it to its own instances (gpu_validation.rs); never
        // through Streamline, whose own messenger crashes on the layer's
        // messages (dlss.rs)
        let validation = if through_streamline {
            None
        } else {
            crate::gpu_validation::Validation::wanted(&vk_entry, flags)
        };
        let offered = validation.is_some();
        let create_instance = |names: &[&std::ffi::CStr], validation: Option<&crate::gpu_validation::Validation>| -> Result<_> {
            let layer_extension = validation.and_then(crate::gpu_validation::Validation::extension);
            let pointers: Vec<_> = names.iter().copied().chain(layer_extension).map(|s| s.as_ptr()).collect();
            let layers = validation.map_or_else(Vec::new, crate::gpu_validation::Validation::layers);
            let mut features = validation.and_then(crate::gpu_validation::Validation::features);
            let mut messenger = validation.and_then(|validation| validation.messenger_info(names));
            let app = vk::ApplicationInfo::default().api_version(api);
            let mut create = vk::InstanceCreateInfo::default()
                .application_info(&app)
                .enabled_layer_names(&layers)
                .enabled_extension_names(&pointers);
            if let Some(features) = features.as_mut() {
                create = create.push_next(features);
            }
            if let Some(messenger) = messenger.as_mut() {
                create = create.push_next(messenger);
            }
            // SAFETY: Proc address types have the same Vulkan ABI. Create-info and its pointees
            // remain valid during the synchronous OpenXR call. OpenXR adds its required extensions.
            let raw = unsafe {
                xr.create_vulkan_instance(
                    system,
                    std::mem::transmute::<vk::PFN_vkGetInstanceProcAddr, xr::sys::platform::VkGetInstanceProcAddr>(
                        vk_entry.static_fn().get_instance_proc_addr,
                    ),
                    &create as *const _ as *const _,
                )
            }?
            .map_err(vk::Result::from_raw)?;
            Ok(raw)
        };
        // a runtime that refuses the DLSS extensions still gets its headset:
        // the instance is made as before and DLSS is not offered in VR
        let open = |validation: Option<&crate::gpu_validation::Validation>| -> Result<_> {
            match create_instance(&enabled, validation) {
                Ok(raw) => Ok((raw, with_dlss)),
                Err(e) if with_dlss => {
                    let raw = create_instance(&instance_extensions, validation)?;
                    log::error!("DLSS: the VR runtime refused the instance with the DLSS extensions ({e}): made without them, FSR draws");
                    Ok((raw, false))
                }
                Err(e) => Err(e),
            }
        };
        // a runtime that refuses the layer still gets its headset, unchecked
        let (raw, with_dlss, validation) = match validation {
            Some(validation) => match open(Some(&validation)) {
                Ok((raw, with_dlss)) => (raw, with_dlss, Some(validation)),
                Err(e) => {
                    log::warn!("AURORA_GPU_VALIDATION: the VR runtime refused the instance with the validation layer ({e})");
                    let (raw, with_dlss) = open(None)?;
                    (raw, with_dlss, None)
                }
            },
            None => {
                let (raw, with_dlss) = open(None)?;
                (raw, with_dlss, None)
            }
        };
        // SAFETY: The runtime returned a valid instance from this loader.
        let raw_instance = unsafe { ash::Instance::load(vk_entry.static_fn(), vk::Instance::from_raw(raw as _)) };
        // SAFETY: Querying the runtime-selected device for the live instance.
        let physical = match unsafe { xr.vulkan_graphics_device(system, raw_instance.handle().as_raw() as _) } {
            Ok(physical) => vk::PhysicalDevice::from_raw(physical as _),
            Err(e) => {
                // the messenger chained on a checked instance reads `validation`,
                // which goes with this function: so does that instance
                if validation.is_some() {
                    // SAFETY: nothing was made from the instance, and nothing uses it after
                    unsafe { raw_instance.destroy_instance(None) };
                }
                return Err(e.into());
            }
        };
        let checked = validation.is_some();
        // SAFETY: the instance was made from `vk_entry` with this
        // validation and wgpu's desired extensions (which have
        // VK_EXT_debug_utils under validation), and is destroyed only by
        // the messenger's drop callback, handed to wgpu-hal below
        let messenger = validation.and_then(|validation| unsafe { validation.messenger(&vk_entry, &raw_instance, &instance_extensions) });
        // SAFETY: The created instance enables wgpu's desired extensions. Ownership moves
        // into HAL, then wgpu (or into the messenger's drop callback, which destroys it
        // after the messenger); the ash clone is only borrowed for OpenXR bootstrap.
        let hi = unsafe {
            hal::vulkan::Instance::from_raw(
                vk_entry.clone(),
                raw_instance.clone(),
                api,
                0,
                None,
                instance_extensions,
                flags,
                Default::default(),
                false,
                messenger.map(|messenger| messenger.drop_callback(raw_instance.clone())),
            )?
        };
        let instance = unsafe { wgpu::Instance::from_hal::<hal::api::Vulkan>(hi) };
        let (unchecked, instead) = if through_streamline {
            (
                "the VR runtime's Vulkan instance, made through Streamline for DLSS,",
                "start with AURORA_DLSS=0",
            )
        } else if offered {
            ("the VR runtime's Vulkan instance", "start without VR")
        } else {
            ("the VR runtime's Vulkan instance", "install the Khronos validation layer")
        };
        if !checked && let Some(text) = crate::main_thread::validation_unreached(flags, unchecked, instead) {
            log::warn!("{text}");
        }
        Ok(Self {
            instance,
            xr,
            system,
            vk_entry,
            raw_instance,
            physical,
            with_dlss,
        })
    }
    pub fn open(
        &self,
        adapter: &wgpu::Adapter,
        descriptor: &wgpu::DeviceDescriptor<'_>,
        fault: &mut crate::gpu_diagnostics::vulkan::Plan,
    ) -> Result<(wgpu::Device, wgpu::Queue)> {
        let Self {
            xr,
            system,
            vk_entry,
            raw_instance,
            physical,
            with_dlss,
            ..
        } = self;
        // the device opened for DLSS before is forgotten, whatever happens
        // below (dlss.rs); false: Streamline is still busy on a lost device, and
        // this one opens without it
        let dlss_free = crate::dlss::opening_device(true);
        let system = *system;
        let physical = *physical;
        let features = descriptor.required_features;
        let limits = descriptor.required_limits.clone();
        // SAFETY: Read-only handle comparison; both handles remain live for this call.
        if unsafe { adapter.as_hal::<hal::api::Vulkan>() }.is_none_or(|a| a.raw_physical_device() != physical) {
            return Err("Viewer GPU differs from the runtime-selected GPU".into());
        }
        // SAFETY: Backend is Vulkan, adapter remains alive throughout bootstrap.
        let ha = unsafe { adapter.as_hal::<hal::api::Vulkan>() }.ok_or("Not Vulkan")?;
        // wgpu's own, and the driver's fault report while it is asked for
        // (gpu_diagnostics, which finds it in the list wgpu-hal is given)
        let device_extensions = |fault: &crate::gpu_diagnostics::vulkan::Plan| {
            let mut names = ha.required_device_extensions(features);
            fault.extensions(&mut names);
            names
        };
        // the DLSS device extensions beside wgpu's (wgpu-hal is told only of
        // its own, as when dlss.rs opens a device); None, the device opens
        // as before and DLSS is not offered in VR
        let dlss_extensions = if *with_dlss && dlss_free {
            crate::dlss::xr_device_extensions(&ha)
        } else {
            None
        };
        let with_dlss = dlss_extensions.is_some();
        let enabled = |fault: &crate::gpu_diagnostics::vulkan::Plan, dlss: bool| {
            let mut names = device_extensions(fault);
            for &name in dlss_extensions.iter().flatten().filter(|_| dlss) {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
            names
        };
        // SAFETY: physical belongs to raw_instance and is valid until wgpu is dropped.
        let family = unsafe { raw_instance.get_physical_device_queue_family_properties(physical) }
            .iter()
            .position(|q| q.queue_flags.contains(vk::QueueFlags::GRAPHICS))
            .ok_or("No graphics queue")? as u32;
        let create_device = |fault: &crate::gpu_diagnostics::vulkan::Plan, dlss: bool| -> Result<_> {
            let names = enabled(fault, dlss);
            let names: Vec<_> = names.iter().map(|s| s.as_ptr()).collect();
            let mut enabled_features = ha.physical_device_features(&device_extensions(fault), features);
            let queues = [vk::DeviceQueueCreateInfo::default()
                .queue_family_index(family)
                .queue_priorities(&[1.0])];
            let mut fault_feature = fault.feature();
            let mut create = vk::DeviceCreateInfo::default()
                .queue_create_infos(&queues)
                .enabled_extension_names(&names);
            if fault.enabled {
                create = create.push_next(&mut fault_feature);
            }
            let create = enabled_features.add_to_device_create(create);
            // SAFETY: All create-info feature/extension storage lives through the synchronous call.
            let raw = unsafe {
                xr.create_vulkan_device(
                    system,
                    std::mem::transmute::<vk::PFN_vkGetInstanceProcAddr, xr::sys::platform::VkGetInstanceProcAddr>(
                        vk_entry.static_fn().get_instance_proc_addr,
                    ),
                    physical.as_raw() as _,
                    &create as *const _ as *const _,
                )
            }?
            .map_err(vk::Result::from_raw)?;
            Ok(raw)
        };
        // refused with the driver's fault report: without it first, DLSS
        // kept; refused with the DLSS extensions: opened as before, the fault
        // report asked for again, and DLSS is not offered in VR (Preferences
        // says why)
        let asked = *fault;
        let (raw, with_dlss) = match fault.or_without(|fault| create_device(fault, with_dlss)) {
            Ok(raw) => (raw, with_dlss),
            Err(e) if with_dlss => {
                log::error!("DLSS: the VR runtime refused the device with the DLSS extensions ({e}): opened without them, FSR draws");
                *fault = asked;
                (fault.or_without(|fault| create_device(fault, false))?, false)
            }
            Err(e) => return Err(e),
        };
        let device_extensions = device_extensions(fault);
        log::info!("OpenXR runtime created Vulkan device");
        // SAFETY: Runtime-created device belongs to the selected adapter and includes HAL features.
        let raw_device = unsafe { ash::Device::load(raw_instance.fp_v1_0(), vk::Device::from_raw(raw as _)) };
        let hd = unsafe {
            ha.device_from_raw(
                raw_device.clone(),
                None,
                &device_extensions,
                features,
                &limits,
                &descriptor.memory_hints,
                family,
                0,
            )?
        };
        let result = unsafe { adapter.create_device_from_hal::<hal::api::Vulkan>(hd, descriptor)? };
        crate::dlss::opened_for_xr(adapter, &result.0, with_dlss);
        Ok(result)
    }
}

fn runtime_class(name: &str) -> &'static str {
    let name = name.to_ascii_lowercase();
    if name.contains("steamvr") || name.contains("steam vr") {
        "SteamVR"
    } else if name.contains("oculus") || name.contains("meta") {
        "Meta"
    } else if name.contains("virtual desktop") || name.contains("vdxr") {
        "Virtual Desktop"
    } else if name.contains("monado") {
        "Monado"
    } else if name.contains("windows mixed reality") || name.contains("microsoft") {
        "Windows Mixed Reality"
    } else {
        "other OpenXR runtime"
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn runtime_names_are_reduced_to_a_closed_public_vocabulary() {
        for (name, expected) in [
            ("SteamVR/OpenXR", "SteamVR"),
            ("Oculus runtime", "Meta"),
            ("Virtual Desktop VDXR", "Virtual Desktop"),
            ("Monado", "Monado"),
            ("Vendor private runtime", "other OpenXR runtime"),
        ] {
            assert_eq!(super::runtime_class(name), expected);
        }
    }

    #[cfg(all(windows, not(feature = "xr-static-loader")))]
    #[test]
    fn windows_loader_candidates_include_exe_dir_and_steamvr() {
        let candidates = super::windows_loader_candidates();
        assert!(!candidates.is_empty());
        assert!(
            candidates.iter().any(|p| p.file_name().and_then(|n| n.to_str()) == Some("openxr_loader.dll")),
            "expected openxr_loader.dll in candidates: {candidates:?}"
        );
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            assert!(candidates.contains(&dir.join("openxr_loader.dll")));
        }
    }
}
