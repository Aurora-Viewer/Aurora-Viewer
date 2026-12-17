// The RTX 30 spike: frame generation (2x only) on SM86 cards, by
// retargeting the DLSS-G provider's embedded SM89 PTX to SM86 in
// mapped memory before NGX loads it (so the driver JITs it), lowering
// the provider's declared minimum architecture from Ada (0x190) to
// Ampere (0x170), patching the Streamline plugin's availability
// branch, and flipping NGX core's two architecture branches around
// each `slDLSSGSetOptions` call. Experimental spike: it answers, on a
// tester RTX 30 card, whether the rewritten PTX fits the provider's
// fatbin slots in 310.9.16 and whether Streamline keeps its frame
// generation plugin at `slInit` with only these patches. The temporal
// midpoint correction of the reference is not ported yet.
//
// This patches libraries the user installed themselves (docs/DLSS.md).
// A build that ever distributes NVIDIA's files with permission must
// remove this spike first, as it must the RTX 40 unlock
// (`dlss_unlock.rs`): it would patch redistributed libraries past
// NVIDIA's hardware gate.
//
// The PTX retarget (fatbin parsing, LZ4 literal editing and the
// structural `.target` validation) follows nefh's
// MFGAmpereUnlock-RenoDx (vendored in mavismmg/MFGAdaUnlock-RenoDx,
// commit 3c70c8b), MIT:
//
//   MIT License
//
//   Copyright (c) 2026 ImDreamt
//   Copyright (c) 2026 mavismmg
//   Copyright (c) 2026 nefh
//
//   Permission is hereby granted, free of charge, to any person obtaining a copy
//   of this software and associated documentation files (the "Software"), to deal
//   in the Software without restriction, including without limitation the rights
//   to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
//   copies of the Software, and to permit persons to whom the Software is
//   furnished to do so, subject to the following conditions:
//
//   The above copyright notice and this permission notice shall be included in all
//   copies or substantial portions of the Software.
//
//   THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
//   IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
//   FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
//   AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
//   LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
//   OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
//   SOFTWARE.
//
// The architecture patterns (the plugin availability branch and the
// two NGX core branches), the minimum-architecture sites and the
// Ampere detection predicate follow MFG-Unlocker by Michael Robles
// (https://github.com/dashdogy/MFG-Unlocker), MIT; that notice stands
// in `dlss_unlock.rs` and NOTICE.md.
//
// See NOTICE.md.

use std::ffi::c_void;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

/// The detected card is an RTX 30 (SM86): NVAPI architecture 0x170
/// with a consumer Ampere implementation (GA102/103/104/106/107;
/// GA100 and GA10B are excluded, as in MFG-Unlocker's Ampere check).
/// Cached: NVAPI is asked once, when frame generation is wanted at
/// the start.
pub fn is_rtx30_card() -> bool {
    detect().0
}

/// (is RTX 30, architecture, implementation, physical GPU count) as
/// NVAPI reported them; all zero where NVAPI could not be asked.
fn detect() -> (bool, u32, u32, u32) {
    static FOUND: OnceLock<(bool, u32, u32, u32)> = OnceLock::new();
    *FOUND.get_or_init(|| {
        let found = detect_uncached();
        match found {
            Some((arch, implementation, count)) => {
                let yes = rtx30_predicate(arch, implementation);
                log::info!(
                    "DLSS RTX 30 check: arch {arch:#x} implementation {implementation} on {count} GPU(s): {}",
                    if yes {
                        "RTX 30, the spike arms"
                    } else {
                        "not RTX 30, libraries untouched"
                    }
                );
                (yes, arch, implementation, count)
            }
            None => {
                log::info!("DLSS RTX 30 check: NVAPI unavailable, libraries untouched");
                (false, 0, 0, 0)
            }
        }
    })
}

/// The detection predicate, pure for the tests. GA100 (implementation
/// 0, SM80, no RT cores) and GA10B (0xB, Tegra) never qualify.
fn rtx30_predicate(architecture: u32, implementation: u32) -> bool {
    architecture == 0x170 && matches!(implementation, 2 | 3 | 4 | 6 | 7)
}

/// NVAPI's architecture of the first RTX 30 GPU found, as
/// (architecture, implementation, physical GPU count); None where
/// NVAPI cannot be loaded or asked. Loads `nvapi64.dll` where the
/// driver has not; never called under the loader lock (from
/// `ensure_init`, under Streamline's start lock).
fn detect_uncached() -> Option<(u32, u32, u32)> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, LoadLibraryW};
    type QueryInterface = unsafe extern "C" fn(u32) -> *mut c_void;
    type Initialize = unsafe extern "C" fn() -> u32;
    type Enumerate = unsafe extern "C" fn(*mut *mut c_void, *mut u32) -> u32;
    type GetArchInfo = unsafe extern "C" fn(*mut c_void, *mut ArchInfo) -> u32;
    #[repr(C)]
    struct ArchInfo {
        version: u32,
        architecture: u32,
        implementation: u32,
        revision: u32,
    }
    let name: Vec<u16> = "nvapi64.dll".encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `name` is NUL-terminated and lives through the calls.
    // The handle is deliberately never freed (the driver keeps it).
    let handle = unsafe { GetModuleHandleW(name.as_ptr()) };
    let handle = if handle.is_null() {
        // SAFETY: `name` is NUL-terminated and lives through the call.
        unsafe { LoadLibraryW(name.as_ptr()) }
    } else {
        handle
    };
    if handle.is_null() {
        return None;
    }
    // SAFETY: `handle` is a live nvapi64.dll handle, `name` NUL-ended ASCII.
    let query_ptr = unsafe { windows_sys::Win32::System::LibraryLoader::GetProcAddress(handle, c"nvapi_QueryInterface".as_ptr().cast()) }
        .map_or(std::ptr::null_mut(), |f| f as *mut c_void);
    // SAFETY: `query_ptr` is nvapi_QueryInterface's address (above).
    let query = unsafe { as_fn::<QueryInterface>(query_ptr) }?;
    // (NVAPI's interface ids for Initialize, EnumeratePhysicalGPUs
    // and GPU_GetArchInfo, as MFG-Unlocker resolves them.)
    // SAFETY: the ids name the functions' types below in nvapi64.dll.
    let (initialize, enumerate, get_arch) = unsafe {
        (
            as_fn::<Initialize>(query(0x0150_e828))?,
            as_fn::<Enumerate>(query(0xe5ac_921f))?,
            as_fn::<GetArchInfo>(query(0xd826_5d24))?,
        )
    };
    // SAFETY: the NVAPI calls' own contracts (buffers sized below).
    if unsafe { initialize() } != 0 {
        return None;
    }
    let mut physical = [std::ptr::null_mut::<c_void>(); 64];
    let mut count = 0u32;
    // SAFETY: `physical` holds 64 handles, `count` is writable.
    if unsafe { enumerate(physical.as_mut_ptr(), &mut count) } != 0 || count == 0 || count > physical.len() as u32 {
        return None;
    }
    for &gpu in &physical[..count as usize] {
        if gpu.is_null() {
            continue;
        }
        let mut info = ArchInfo {
            version: (std::mem::size_of::<ArchInfo>() as u32) | (2 << 16),
            architecture: 0,
            implementation: 0,
            revision: 0,
        };
        // SAFETY: `gpu` is an enumerated NVAPI handle, `info` sized above.
        if unsafe { get_arch(gpu, &mut info) } == 0 && rtx30_predicate(info.architecture, info.implementation) {
            return Some((info.architecture, info.implementation, count));
        }
    }
    // No RTX 30 GPU: report the first GPU's arch for the log line.
    let first = physical[0];
    if first.is_null() {
        return Some((0, 0, count));
    }
    let mut info = ArchInfo {
        version: (std::mem::size_of::<ArchInfo>() as u32) | (2 << 16),
        architecture: 0,
        implementation: 0,
        revision: 0,
    };
    // SAFETY: as above.
    let _ = unsafe { get_arch(first, &mut info) };
    Some((info.architecture, info.implementation, count))
}

/// `p`, an address the library gave for a function, as `F`; None for
/// null or a wrong-sized pointer (as `dlss.rs`'s loader does).
///
/// # Safety
/// `F` is that function's pointer type.
unsafe fn as_fn<F: Copy>(p: *mut c_void) -> Option<F> {
    if p.is_null() || std::mem::size_of::<F>() != std::mem::size_of::<usize>() {
        return None;
    }
    // SAFETY: a non-null address read as the pointer type the caller
    // names (checked to be address-sized).
    Some(unsafe { std::mem::transmute_copy(&p) })
}

/// Both patches are in, for this process (see `dlss_unlock.rs`).
static APPLIED: AtomicBool = AtomicBool::new(false);
/// A refusal was settled (a version, a path or a pattern).
static REFUSED: AtomicBool = AtomicBool::new(false);

/// One attempt's outcome, for [`settle`].
enum Attempt {
    Applied(String),
    Refused(String),
    NotLoaded,
}

/// Loads both libraries from `dir` and patches them for the RTX 30
/// spike ([`crate::dlss`] calls this just before `slInit` when frame
/// generation is wanted at the start on an RTX 30 card), true where
/// every stage is in. The libraries stay loaded for the process:
/// Streamline and NGX then load the same patched images.
/// A missing provider library was logged already ([`crate::dlss_unlock::load`]).
static PROVIDER_LOAD_LOGGED: AtomicBool = AtomicBool::new(false);
/// A missing plugin library was logged already ([`crate::dlss_unlock::load`]).
static WRAPPER_LOAD_LOGGED: AtomicBool = AtomicBool::new(false);

pub fn prepare(dir: &str) -> bool {
    let folder = Path::new(dir);
    crate::dlss_unlock::load(&folder.join("nvngx_dlssg.dll"), "nvngx_dlssg.dll", &PROVIDER_LOAD_LOGGED);
    crate::dlss_unlock::load(&folder.join("sl.dlss_g.dll"), "sl.dlss_g.dll", &WRAPPER_LOAD_LOGGED);
    settle(attempt(folder))
}

/// Records an attempt (logging it once), as [`prepare`] answers it.
fn settle(outcome: Attempt) -> bool {
    if APPLIED.load(Ordering::Relaxed) {
        return true;
    }
    if REFUSED.load(Ordering::Relaxed) {
        return false;
    }
    match outcome {
        Attempt::Applied(what) => {
            APPLIED.store(true, Ordering::Relaxed);
            log::info!("DLSS: RTX 30 frame generation prepared here ({what}; experimental, 2x only)");
            true
        }
        Attempt::Refused(why) => {
            REFUSED.store(true, Ordering::Relaxed);
            log::warn!("DLSS: RTX 30 frame generation refused here: {why}; frame generation stays as NVIDIA reports it");
            false
        }
        Attempt::NotLoaded => false,
    }
}

/// Both libraries' patches for the spike, each stage gated on its
/// exact site; every write is recorded so a later stage's refusal
/// rolls the earlier ones back (nothing half-patched reaches
/// Streamline). Err with the reason, for the log.
fn attempt(folder: &Path) -> Attempt {
    let provider_path = folder.join("nvngx_dlssg.dll");
    let wrapper_path = folder.join("sl.dlss_g.dll");
    let (Some(provider), Some(wrapper)) = (
        crate::dlss_unlock::module_at("nvngx_dlssg.dll", &provider_path),
        crate::dlss_unlock::module_at("sl.dlss_g.dll", &wrapper_path),
    ) else {
        return Attempt::NotLoaded;
    };
    match apply(provider, &provider_path, wrapper, &wrapper_path) {
        Ok(what) => Attempt::Applied(what),
        Err(why) => Attempt::Refused(why),
    }
}

fn apply(provider: usize, provider_path: &Path, wrapper: usize, wrapper_path: &Path) -> Result<String, String> {
    use crate::dlss_unlock::{PROVIDER_VERSION, WRAPPER_VERSION, file_version, version_text};
    if file_version(provider_path) != Some(PROVIDER_VERSION) {
        return Err(format!(
            "the frame generation library is version {:?}, only {} is tested",
            file_version(provider_path),
            version_text(PROVIDER_VERSION)
        ));
    }
    if file_version(wrapper_path) != Some(WRAPPER_VERSION) {
        return Err(format!(
            "the Streamline frame generation plugin is version {:?}, only {} is tested",
            file_version(wrapper_path),
            version_text(WRAPPER_VERSION)
        ));
    }
    // (the written (address, original bytes) pairs, for rollback)
    let mut txn: Vec<(usize, Vec<u8>)> = Vec::new();
    let staged = apply_stages(provider, wrapper, &mut txn);
    match staged {
        Ok(what) => Ok(what),
        Err(why) => {
            rollback(&txn);
            Err(why)
        }
    }
}

/// Writes `bytes` at `addr` through `dlss_unlock`'s checked patch,
/// recording the bytes replaced for [`rollback`].
fn write_txn(addr: usize, bytes: &[u8], txn: &mut Vec<(usize, Vec<u8>)>) -> Result<(), String> {
    // SAFETY: `addr`/`bytes` name a validated site inside a loaded
    // module (every caller checks its range first); the originals
    // are read back for the rollback record before the write.
    let original = unsafe { std::slice::from_raw_parts(addr as *const u8, bytes.len()) }.to_vec();
    crate::dlss_unlock::patch_bytes(addr, bytes)?;
    txn.push((addr, original));
    Ok(())
}

/// Puts every recorded write back, newest first, best effort (each
/// restore is checked by `patch_bytes`; a refusal is logged).
fn rollback(txn: &[(usize, Vec<u8>)]) {
    for (addr, original) in txn.iter().rev() {
        if let Err(why) = crate::dlss_unlock::patch_bytes(*addr, original) {
            log::warn!("DLSS: rolling back an RTX 30 patch at {addr:#x} was refused: {why}");
        }
    }
}

/// The spike's stages in order (payloads first, then the minimum
/// architecture, then the plugin branch), each refusing whole.
fn apply_stages(provider: usize, wrapper: usize, txn: &mut Vec<(usize, Vec<u8>)>) -> Result<String, String> {
    // 1. The provider's SM89 PTX containers, retargeted to SM86.
    let (ptx_writes, unchanged) = plan_ptx(provider)?;
    if ptx_writes.is_empty() && unchanged == 0 {
        return Err("no SM89 PTX container was found in the frame generation library".into());
    }
    let retargeted = ptx_writes.len();
    for (addr, bytes) in &ptx_writes {
        write_txn(*addr, bytes, txn)?;
    }
    log::info!("DLSS RTX 30: {retargeted} PTX container(s) retargeted SM89 to SM86 in memory ({unchanged} already SM86)");
    // 2a. The provider's minimum-architecture export.
    match arch_export_site(provider)? {
        ArchSite::Patch(addr) => {
            write_txn(addr, &[0x70], txn)?;
            log::info!("DLSS RTX 30: minimum architecture export lowered 0x190 to 0x170");
        }
        ArchSite::Already => log::info!("DLSS RTX 30: minimum architecture export already lowered"),
    }
    // 2b. The Vulkan requirements record's minimum architecture.
    match requirements_imm_site(provider)? {
        ArchSite::Patch(addr) => {
            write_txn(addr, &[0x70], txn)?;
            log::info!("DLSS RTX 30: Vulkan requirements minimum arch lowered 0x190 to 0x170");
        }
        ArchSite::Already => log::info!("DLSS RTX 30: Vulkan requirements minimum arch already lowered"),
    }
    // 3. The plugin's availability branch (permanent, the spike's
    // simplest form: the branch is crossed at plugin start).
    match availability_site(wrapper)? {
        ArchSite::Patch(addr) => {
            write_txn(addr, &[0xEB], txn)?;
            log::info!("DLSS RTX 30: Streamline plugin availability branch patched");
        }
        ArchSite::Already => log::info!("DLSS RTX 30: Streamline plugin availability already patched"),
    }
    Ok(format!(
        "{retargeted} PTX container(s) retargeted SM89 to SM86 in memory, minimum arch lowered to 0x170, plugin availability patched"
    ))
}

/// A patch site: patch the byte at the address, or already the
/// patch's value (a second start in the same process).
enum ArchSite {
    Patch(usize),
    Already,
}

/// The provider's `NVSDK_NGX_GetGPUArchitecture` immediate (the
/// `mov eax, 0x190; ret` export): its single differing byte. Err
/// where the export is not exactly that shape.
fn arch_export_site(provider: usize) -> Result<ArchSite, String> {
    let addr =
        export_addr(provider, c"NVSDK_NGX_GetGPUArchitecture").ok_or("the frame generation library has no minimum-architecture export")?;
    // SAFETY: `addr` is the export's code in the loaded provider;
    // six bytes are read, the export's whole body by its shape check.
    let code = unsafe { std::slice::from_raw_parts(addr as *const u8, 6) };
    match code {
        [0xB8, 0x90, 0x01, 0, 0, 0xC3] => Ok(ArchSite::Patch(addr + 1)),
        [0xB8, 0x70, 0x01, 0, 0, 0xC3] => Ok(ArchSite::Already),
        _ => Err("unrecognized minimum-architecture export".into()),
    }
}

/// The address of export `name` in the module at `base`, or None.
fn export_addr(base: usize, name: &std::ffi::CStr) -> Option<usize> {
    // SAFETY: `base` is a live module handle (from `module_at`),
    // never freed; `name` is NUL-ended ASCII.
    let p = unsafe { windows_sys::Win32::System::LibraryLoader::GetProcAddress(base as *mut c_void, name.as_ptr().cast()) }
        .map_or(std::ptr::null_mut(), |f| f as *mut c_void);
    (!p.is_null()).then_some(p as usize)
}

/// The Vulkan requirements record's architecture immediate: the one
/// `mov dword [rsp+disp], 0x190` (or the lowered `0x170`) that
/// follows `mov dword [rsp+disp-4], 0x0B` (the frame generation
/// feature id) in the export's first bytes. Err where the export is
/// absent or the shape is not exactly that. Byte scan, not a decoder:
/// the spike's simplification of MFG-Unlocker's decoded scan, bounded
/// to 0x4000 bytes from the export and to its executable section.
fn requirements_imm_site(provider: usize) -> Result<ArchSite, String> {
    let addr = export_addr(provider, c"NVSDK_NGX_VULKAN_GetFeatureRequirements")
        .ok_or("the frame generation library has no Vulkan requirements export")?;
    let (size, sections) = crate::dlss_unlock::image_sections(provider).ok_or("the frame generation library is not a PE32+ image")?;
    let off = addr.checked_sub(provider).ok_or("the requirements export is outside its library")?;
    let section_end = sections
        .iter()
        .filter(|&&(_, _, chars)| chars & 0x2000_0000 != 0)
        .map(|&(start, end, _)| (start, end))
        .find(|&(start, end)| off >= start && off < end)
        .map(|(_, end)| end)
        .ok_or("the requirements export is not in an executable section")?;
    let end = (off + 0x4000).min(section_end).min(size);
    // SAFETY: `off..end` is inside the loaded provider image (the
    // layout above, clamped), which stays loaded for the process.
    let image = unsafe { std::slice::from_raw_parts(provider as *const u8, size) };
    let at = requirements_at(&image[off..end]).ok_or("the Vulkan requirements record was not found exactly once")?;
    let imm = provider + off + at;
    match &image[off + at..off + at + 4] {
        [0x90, 0x01, 0, 0] => Ok(ArchSite::Patch(imm)),
        [0x70, 0x01, 0, 0] => Ok(ArchSite::Already),
        _ => Err("the Vulkan requirements minimum arch is not the tested one".into()),
    }
}

/// [`requirements_imm_site`]'s scan, pure for the tests: the offset
/// of the architecture immediate's low byte, or None where the
/// stores are not exactly one architecture store preceded by the
/// frame generation feature store at disp-4.
fn requirements_at(bytes: &[u8]) -> Option<usize> {
    let mut stores: Vec<(usize, u8, u32)> = Vec::new();
    for i in 0..bytes.len().saturating_sub(7) {
        if bytes[i] == 0xC7 && bytes[i + 1] == 0x44 && bytes[i + 2] == 0x24 {
            let imm = u32::from_le_bytes([bytes[i + 4], bytes[i + 5], bytes[i + 6], bytes[i + 7]]);
            stores.push((i, bytes[i + 3], imm));
        }
    }
    let arch: Vec<&(usize, u8, u32)> = stores
        .iter()
        .filter(|&&(_, _, imm)| imm == 0x190 || imm == 0x170 || imm == 0x160)
        .collect();
    let [(pos, disp, _)] = arch.as_slice() else {
        return None;
    };
    let paired = stores
        .iter()
        .any(|&(p, d, imm)| p < *pos && imm == 0x0B && d == disp.wrapping_sub(4));
    paired.then_some(pos + 4)
}

/// The Streamline plugin's availability branch (MFG-Unlocker's
/// Ampere pattern, both its forms), masked: the conditional jump at
/// branch offset 5 (4 in the legacy form) becomes unconditional.
/// Err where neither form matches exactly once in the executable
/// ranges. A branch already unconditional is [`ArchSite::Already`].
fn availability_site(wrapper: usize) -> Result<ArchSite, String> {
    let (size, sections) = crate::dlss_unlock::image_sections(wrapper).ok_or("the Streamline plugin is not a PE32+ image")?;
    let ranges: Vec<(usize, usize)> = sections
        .into_iter()
        .filter(|&(_, _, chars)| chars & 0x2000_0000 != 0)
        .map(|(start, end, _)| (start, end))
        .collect();
    // SAFETY: `size` bytes at `wrapper` are the loaded plugin image
    // the layout was read from; it stays loaded for the process.
    let image = unsafe { std::slice::from_raw_parts(wrapper as *const u8, size) };
    let site = |pattern: &[u8], mask: &[u8], offset: usize| {
        crate::dlss_unlock::find_unique_masked(image, &ranges, pattern, mask).map(|at| (at + offset, image[at + offset]))
    };
    // (the two forms, each also with its branch byte already patched)
    let mut patched = AVAILABILITY_PATTERN;
    patched[AVAILABILITY_BRANCH] = 0xEB;
    let mut patched_legacy = AVAILABILITY_LEGACY_PATTERN;
    patched_legacy[AVAILABILITY_LEGACY_BRANCH] = 0xEB;
    for (pattern, mask, offset) in [
        (&AVAILABILITY_PATTERN[..], &AVAILABILITY_MASK[..], AVAILABILITY_BRANCH),
        (&patched[..], &AVAILABILITY_MASK[..], AVAILABILITY_BRANCH),
        (
            &AVAILABILITY_LEGACY_PATTERN[..],
            &AVAILABILITY_LEGACY_MASK[..],
            AVAILABILITY_LEGACY_BRANCH,
        ),
        (&patched_legacy[..], &AVAILABILITY_LEGACY_MASK[..], AVAILABILITY_LEGACY_BRANCH),
    ] {
        if let Some((addr, byte)) = site(pattern, mask, offset) {
            return match byte {
                0x75 => Ok(ArchSite::Patch(wrapper + addr)),
                0xEB => Ok(ArchSite::Already),
                _ => Err("the plugin availability branch is not the tested one".into()),
            };
        }
    }
    Err("the Streamline plugin's availability branch was not found exactly once".into())
}

/// The plugin availability pattern and its mask (MFG-Unlocker,
/// `ampere_patterns.h`): a zero mask byte is a wildcard.
const AVAILABILITY_PATTERN: [u8; 50] = [
    0x83, 0x7C, 0x24, 0x7C, 0x00, 0x75, 0x7E, 0x80, 0x3D, 0x25, 0x75, 0x03, 0x00, 0x00, 0x0F, 0x84, 0x26, 0xFE, 0xFF, 0xFF, 0x48, 0x8B,
    0x0D, 0x1F, 0x75, 0x03, 0x00, 0x48, 0x8D, 0x15, 0x90, 0xF7, 0x01, 0x00, 0x4C, 0x8D, 0x0D, 0x69, 0xE6, 0x01, 0x00, 0x41, 0xB8, 0x0C,
    0x00, 0x00, 0x00, 0x48, 0x8B, 0x01,
];
const AVAILABILITY_MASK: [u8; 50] = [
    0xFF, 0xFF, 0xFF, 0x00, 0xFF, 0xFF, 0x00, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF,
    0xFF, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0x00,
    0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF,
];
const AVAILABILITY_BRANCH: usize = 5;
/// The legacy form of the same branch (older Streamline generations).
const AVAILABILITY_LEGACY_PATTERN: [u8; 36] = [
    0x83, 0x7D, 0xF3, 0x00, 0x75, 0x70, 0x48, 0x8B, 0x0D, 0x00, 0x00, 0x00, 0x00, 0x48, 0x8D, 0x15, 0x00, 0x00, 0x00, 0x00, 0x4C, 0x8D,
    0x0D, 0x00, 0x00, 0x00, 0x00, 0x41, 0xB8, 0x0C, 0x00, 0x00, 0x00, 0x48, 0x8B, 0x01,
];
const AVAILABILITY_LEGACY_MASK: [u8; 36] = [
    0xFF, 0xFF, 0x00, 0xFF, 0xFF, 0x00, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF,
    0xFF, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF,
];
const AVAILABILITY_LEGACY_BRANCH: usize = 4;

/// Plain LZ4 block decompression into exactly `dst_len` bytes (nefh's
/// `fatbin.hpp`), with the optional literal mapping: where the
/// decoded byte at `wanted` came from in `src`, so one decoded byte
/// can be edited in place where it is an independent literal. None
/// where the block is malformed or the sizes disagree.
fn lz4_decompress(src: &[u8], dst_len: usize, wanted: Option<usize>) -> Option<(Vec<u8>, Option<usize>)> {
    fn extend(src: &[u8], input: &mut usize, length: &mut usize, dst_len: usize) -> bool {
        if *length != 15 {
            return true;
        }
        loop {
            let Some(&extra) = src.get(*input) else {
                return false;
            };
            let extra = extra as usize;
            *input += 1;
            if *length > dst_len || extra > dst_len - *length {
                return false;
            }
            *length += extra;
            if extra != 255 {
                return true;
            }
        }
    }
    let mut dst = vec![0u8; dst_len];
    let (mut input, mut out) = (0usize, 0usize);
    let mut literal = None;
    while input < src.len() {
        let token = src[input] as usize;
        input += 1;
        let mut length = token >> 4;
        if !extend(src, &mut input, &mut length, dst_len) || length > src.len() - input || length > dst_len - out {
            return None;
        }
        if let Some(w) = wanted
            && (out..out + length).contains(&w)
        {
            literal = Some(input + (w - out));
        }
        dst[out..out + length].copy_from_slice(&src[input..input + length]);
        input += length;
        out += length;
        if input == src.len() {
            return (out == dst_len).then_some((dst, literal));
        }
        if src.len() - input < 2 {
            return None;
        }
        let distance = u16::from_le_bytes([src[input], src[input + 1]]) as usize;
        input += 2;
        if distance == 0 || distance > out {
            return None;
        }
        length = token & 15;
        // (match lengths are bounded by the output check below)
        if !extend(src, &mut input, &mut length, usize::MAX) {
            return None;
        }
        length += 4;
        if length > dst_len - out {
            return None;
        }
        // (LZ4 match copies may overlap: byte at a time, as the format says.)
        for i in 0..length {
            let at = out + i;
            if distance > at {
                return None;
            }
            dst[at] = dst[at - distance];
        }
        out += length;
    }
    (out == dst_len).then_some((dst, literal))
}

/// The LZ4 block hash of the four bytes at `pos` (nefh's).
fn lz4_hash(data: &[u8], pos: usize) -> usize {
    ((u32::from_le_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]]).wrapping_mul(2_654_435_761)) >> 16) as usize
}

/// Plain LZ4 block compression (nefh's fast parser): the compressed
/// `source` where it fits `max_bytes`, round-tripped through
/// [`lz4_decompress`] before it is handed back; None where it does
/// not fit or does not round-trip. Startup-only work.
fn lz4_compress(source: &[u8], max_bytes: usize) -> Option<Vec<u8>> {
    if source.is_empty() || source.len() > 32 * 1024 * 1024 || max_bytes == 0 {
        return None;
    }
    const NONE: i32 = -1;
    let mut head = [NONE; 1 << 16];
    let mut chain = vec![NONE; source.len()];
    let insert = |head: &mut [i32; 1 << 16], chain: &mut [i32], pos: usize| {
        if pos + 4 <= source.len() {
            let h = lz4_hash(source, pos);
            chain[pos] = head[h];
            head[h] = pos as i32;
        }
    };
    let best_match = |head: &[i32; 1 << 16], chain: &[i32], pos: usize| -> (usize, usize) {
        // (length, source position); length 0 where no match pays.
        if pos + 4 > source.len() || pos + 12 > source.len() {
            return (0, 0);
        }
        let max_length = source.len() - 5 - pos;
        if max_length < 4 {
            return (0, 0);
        }
        let (mut best_len, mut best_at) = (0usize, 0usize);
        let mut candidate = head[lz4_hash(source, pos)];
        let mut searched = 0usize;
        while candidate != NONE && searched < 65535 {
            searched += 1;
            let previous = candidate as usize;
            if previous >= pos || pos - previous > 65535 {
                break;
            }
            if source[previous..previous + 4] == source[pos..pos + 4] {
                let mut length = 4;
                while length < max_length && source[previous + length] == source[pos + length] {
                    length += 1;
                }
                if length > best_len {
                    (best_len, best_at) = (length, previous);
                    if length == max_length {
                        break;
                    }
                }
            }
            candidate = chain[previous];
        }
        (best_len, best_at)
    };
    let write_length = |output: &mut Vec<u8>, mut value: usize| {
        while value >= 255 {
            output.push(255);
            value -= 255;
        }
        output.push(value as u8);
    };
    let mut output: Vec<u8> = Vec::new();
    let mut anchor = 0usize;
    let mut pos = 0usize;
    while pos + 4 <= source.len() {
        let (mut length, mut from) = best_match(&head, &chain, pos);
        if length < 4 {
            insert(&mut head, &mut chain, pos);
            pos += 1;
            continue;
        }
        // (one-byte lazy parsing, as the reference's)
        while pos + 5 <= source.len() {
            insert(&mut head, &mut chain, pos);
            let (next_len, next_at) = best_match(&head, &chain, pos + 1);
            if next_len < length + 1 {
                break;
            }
            pos += 1;
            (length, from) = (next_len, next_at);
        }
        let literals = pos - anchor;
        let encoded_match = length - 4;
        output.push(((literals.min(15) << 4) | encoded_match.min(15)) as u8);
        if literals >= 15 {
            write_length(&mut output, literals - 15);
        }
        output.extend_from_slice(&source[anchor..pos]);
        let distance = (pos - from) as u16;
        output.extend_from_slice(&distance.to_le_bytes());
        if encoded_match >= 15 {
            write_length(&mut output, encoded_match - 15);
        }
        if output.len() > max_bytes {
            return None;
        }
        let match_end = pos + length;
        for cursor in pos..match_end {
            if cursor + 4 > source.len() {
                break;
            }
            if head[lz4_hash(source, cursor)] != cursor as i32 {
                insert(&mut head, &mut chain, cursor);
            }
        }
        pos = match_end;
        anchor = pos;
    }
    let literals = source.len() - anchor;
    output.push((literals.min(15) << 4) as u8);
    if literals >= 15 {
        write_length(&mut output, literals - 15);
    }
    output.extend_from_slice(&source[anchor..]);
    if output.len() > max_bytes {
        return None;
    }
    let (decoded, _) = lz4_decompress(&output, source.len(), None)?;
    (decoded == source).then_some(output)
}

/// A fatbin container's magic and bounds (nefh's `fatbin.hpp`
/// layout: a 16-byte header, then entries of at least 64 bytes).
const FATBIN_MAGIC: u32 = 0xBA55_ED50;
const FATBIN_HEADER: usize = 16;
const MAX_PTX: usize = 32 * 1024 * 1024;
const MAX_FATBIN: usize = 64 * 1024 * 1024;

/// One fatbin entry (kind 1 is PTX, 2 a cubin image).
struct FatEntry {
    offset: usize,
    header_bytes: usize,
    payload_bytes: usize,
    compressed_bytes: usize,
    kind: u16,
    arch: u32,
    flags: u64,
    unpacked_bytes: usize,
}

impl FatEntry {
    fn payload_offset(&self) -> usize {
        self.offset + self.header_bytes
    }
    fn end(&self) -> usize {
        self.payload_offset() + self.payload_bytes
    }
}

fn u16_at(bytes: &[u8], off: usize) -> Option<u16> {
    bytes.get(off..off + 2).map(|s| u16::from_le_bytes([s[0], s[1]]))
}
fn u32_at(bytes: &[u8], off: usize) -> Option<u32> {
    bytes.get(off..off + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}
fn u64_at(bytes: &[u8], off: usize) -> Option<u64> {
    bytes
        .get(off..off + 8)
        .map(|s| u64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
}

/// Parses one fatbin container exactly as nefh's does (bounded
/// header and entry layout), returning its entries and the
/// container's end offset. Err with the reason where it is not one.
fn parse_fatbin(bytes: &[u8]) -> Result<(Vec<FatEntry>, usize), String> {
    if bytes.len() < FATBIN_HEADER
        || bytes.len() > MAX_FATBIN
        || u32_at(bytes, 0) != Some(FATBIN_MAGIC)
        || u16_at(bytes, 4) != Some(1)
        || u16_at(bytes, 6) != Some(FATBIN_HEADER as u16)
    {
        return Err("invalid fatbin bounds/layout".into());
    }
    let payload = u64_at(bytes, 8).ok_or("invalid fatbin bounds/layout")? as usize;
    if payload > bytes.len() - FATBIN_HEADER {
        return Err("invalid fatbin bounds/layout".into());
    }
    let end = FATBIN_HEADER + payload;
    let mut entries = Vec::new();
    let mut offset = FATBIN_HEADER;
    while offset < end {
        if end - offset < 64 || entries.len() == 32 {
            return Err("invalid fatbin bounds/layout".into());
        }
        let at = offset;
        let (kind, header_bytes, stored, compressed, unpacked) = (
            u16_at(bytes, at).ok_or("invalid fatbin bounds/layout")?,
            u32_at(bytes, at + 4).ok_or("invalid fatbin bounds/layout")? as usize,
            u64_at(bytes, at + 8).ok_or("invalid fatbin bounds/layout")? as usize,
            u32_at(bytes, at + 16).ok_or("invalid fatbin bounds/layout")? as usize,
            u64_at(bytes, at + 56).ok_or("invalid fatbin bounds/layout")? as usize,
        );
        if (kind != 1 && kind != 2)
            || u16_at(bytes, at + 2) != Some(0x101)
            || !(64..=4096).contains(&header_bytes)
            || header_bytes % 8 != 0
            || stored % 8 != 0
            || header_bytes > end - offset
            || stored > end - offset - header_bytes
            || compressed > stored
            || unpacked > MAX_PTX
        {
            return Err("invalid fatbin bounds/layout".into());
        }
        entries.push(FatEntry {
            offset,
            header_bytes,
            payload_bytes: stored,
            compressed_bytes: compressed,
            kind,
            arch: u32_at(bytes, at + 28).ok_or("invalid fatbin bounds/layout")?,
            flags: u64_at(bytes, at + 40).ok_or("invalid fatbin bounds/layout")?,
            unpacked_bytes: unpacked,
        });
        offset = entries.last().map_or(offset, FatEntry::end);
    }
    if offset != end || entries.is_empty() {
        return Err("invalid fatbin bounds/layout".into());
    }
    Ok((entries, end))
}

/// Decodes one kind-1 entry's PTX (LZ4 block where compressed, raw
/// where not); None where the encoding does not prove out.
fn decode_ptx(bytes: &[u8], entry: &FatEntry) -> Option<Vec<u8>> {
    if entry.kind != 1 || entry.payload_offset() > bytes.len() || entry.payload_bytes > bytes.len() - entry.payload_offset() {
        return None;
    }
    let payload = &bytes[entry.payload_offset()..entry.payload_offset() + entry.payload_bytes];
    if entry.compressed_bytes > 0 {
        if entry.unpacked_bytes == 0 || entry.compressed_bytes > entry.payload_bytes {
            return None;
        }
        let (raw, _) = lz4_decompress(&payload[..entry.compressed_bytes], entry.unpacked_bytes, None)?;
        (!raw.is_empty()).then_some(raw)
    } else {
        (!payload.is_empty()).then_some(payload.to_vec())
    }
}

/// The `.target sm_<source>` digits' (offset, length) in decoded
/// PTX `raw`, structurally (nefh's `FindTargetDigits`): exactly one
/// `.target`, one `.version` and one `.address_size 64`, an `.entry`
/// somewhere, and nothing but zeros after the first NUL. Comments
/// and strings are blanked first, so a filename or comment holding
/// `sm_89` is never retargeted. None where the header is not that.
fn find_target_digits(raw: &[u8], source_sm: u32) -> Option<(usize, usize)> {
    let nul = raw.iter().position(|&b| b == 0)?;
    if raw[nul..].iter().any(|&b| b != 0) {
        return None;
    }
    let mut text = raw[..nul].to_vec();
    let (mut block_comment, mut quoted) = (false, false);
    let mut i = 0usize;
    while i < text.len() {
        if block_comment {
            if text[i] == b'*' && text.get(i + 1) == Some(&b'/') {
                text[i] = b' ';
                text[i + 1] = b' ';
                i += 2;
                block_comment = false;
            } else {
                if text[i] != b'\n' {
                    text[i] = b' ';
                }
                i += 1;
            }
            continue;
        }
        if quoted {
            let c = text[i];
            text[i] = b' ';
            if c == b'\\' && i + 1 < text.len() {
                text[i + 1] = b' ';
                i += 2;
            } else if c == b'"' {
                quoted = false;
                i += 1;
            } else if c == b'\n' {
                return None;
            } else {
                i += 1;
            }
            continue;
        }
        if text[i] == b'"' {
            text[i] = b' ';
            quoted = true;
            i += 1;
        } else if text[i] == b'/' && text.get(i + 1) == Some(&b'*') {
            text[i] = b' ';
            text[i + 1] = b' ';
            i += 2;
            block_comment = true;
        } else if text[i] == b'/' && text.get(i + 1) == Some(&b'/') {
            while i < text.len() && text[i] != b'\n' {
                text[i] = b' ';
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    if block_comment || quoted {
        return None;
    }
    let trim = |bytes: &[u8], mut lo: usize, mut hi: usize| {
        while lo < hi && matches!(bytes[lo], b' ' | b'\t' | b'\r') {
            lo += 1;
        }
        while hi > lo && matches!(bytes[hi - 1], b' ' | b'\t' | b'\r') {
            hi -= 1;
        }
        (lo, hi)
    };
    let (mut targets, mut versions, mut addresses) = (0usize, 0usize, 0usize);
    let mut digit = None;
    let mut line_start = 0usize;
    while line_start < text.len() {
        let line_end = text[line_start..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(text.len(), |p| line_start + p);
        let (lo, hi) = trim(&text, line_start, line_end);
        let line = &text[lo..hi];
        let directive = |name: &[u8]| line.len() > name.len() && line.starts_with(name) && matches!(line[name.len()], b' ' | b'\t');
        if directive(b".target") {
            let (spec_lo, spec_hi) = trim(&text, lo + 7, hi);
            let spec = &text[spec_lo..spec_hi];
            let target_len = spec.iter().position(|&b| matches!(b, b',' | b' ' | b'\t')).unwrap_or(spec.len());
            let target = &spec[..target_len];
            let mut wanted = b"sm_".to_vec();
            wanted.extend_from_slice(source_sm.to_string().as_bytes());
            targets += 1;
            if target != wanted.as_slice() || targets != 1 {
                return None;
            }
            digit = Some((spec_lo + 3, target_len - 3));
        } else if directive(b".version") {
            let (v_lo, v_hi) = trim(&text, lo + 8, hi);
            let version = &text[v_lo..v_hi];
            let dot = version.iter().position(|&b| b == b'.')?;
            let digits = |s: &[u8]| !s.is_empty() && s.iter().all(|b| b.is_ascii_digit());
            versions += 1;
            if !digits(&version[..dot]) || !digits(&version[dot + 1..]) || versions != 1 {
                return None;
            }
        } else if directive(b".address_size") {
            let (a_lo, a_hi) = trim(&text, lo + 13, hi);
            addresses += 1;
            if &text[a_lo..a_hi] != b"64" || addresses != 1 {
                return None;
            }
        }
        line_start = line_end + 1;
    }
    let has_entry = text.windows(6).any(|w| w == b".entry");
    (targets == 1 && versions == 1 && addresses == 1 && has_entry)
        .then_some(digit)
        .flatten()
}

/// Retargets one fatbin container's selected SM89 PTX entry to SM86
/// (nefh's `Retarget`, SM86 path): the replacement container bytes,
/// same length as the span `bytes` covers to its end. Ok(None) where
/// the container needs nothing (it already carries SM86, or nothing
/// above SM86). Err with the reason where a higher PTX entry exists
/// but cannot be retargeted in place.
fn retarget_container(bytes: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let (entries, end) = parse_fatbin(bytes)?;
    if entries.iter().any(|e| e.arch == 86) {
        return Ok(None);
    }
    // (the closest higher PTX target, exactly one entry of it)
    let selected = entries.iter().filter(|e| e.kind == 1 && e.arch > 86).min_by_key(|e| e.arch);
    let Some(entry) = selected else {
        if entries.iter().any(|e| e.arch > 86) {
            return Err("higher-target images have no retargetable PTX entry".into());
        }
        return Ok(None);
    };
    if entries.iter().filter(|e| e.kind == 1 && e.arch == entry.arch).count() != 1 {
        return Err(format!("ambiguous SM{} PTX entries", entry.arch));
    }
    if entry.header_bytes < 64 || entry.header_bytes % 8 != 0 {
        return Err("PTX compression sizes/layout are incomplete".into());
    }
    let raw = decode_ptx(bytes, entry).ok_or("invalid PTX payload encoding")?;
    let (digit, digit_len) = find_target_digits(&raw, entry.arch).ok_or("PTX header is not structurally valid")?;
    let digits: &[u8] = b"86";
    let mut expected = raw.clone();
    if digit_len != digits.len() || digit + digit_len > expected.len() {
        return Err("retargeted PTX storage rebuild failed".into());
    }
    expected[digit..digit + digit_len].copy_from_slice(digits);
    let mut replacement = bytes[..end].to_vec();
    let single = entries.len() == 1;
    // (the reference's packed-half mixed layout: SM120 PTX, SM89 PTX, SM89 cubin)
    let mixed = entries.len() == 3
        && entries[0].kind == 1
        && entries[0].arch > entry.arch
        && entries[1].kind == 1
        && entries[1].arch == entry.arch
        && entries[2].kind == 2
        && entries[2].arch == entry.arch;
    let mut independent = digit_len == digits.len();
    if independent && entry.compressed_bytes == 0 {
        let at = entry.payload_offset() + digit;
        replacement[at..at + digits.len()].copy_from_slice(digits);
    } else if independent {
        let payload_at = entry.payload_offset();
        let compressed = &bytes[payload_at..payload_at + entry.compressed_bytes];
        for (k, &want) in digits.iter().enumerate() {
            if raw[digit + k] == want {
                continue;
            }
            let Some((_, Some(literal))) = lz4_decompress(compressed, raw.len(), Some(digit + k)) else {
                independent = false;
                break;
            };
            if literal >= entry.compressed_bytes || compressed[literal] != raw[digit + k] {
                independent = false;
                break;
            }
            replacement[payload_at + literal] = want;
        }
        if independent {
            let edited = &replacement[payload_at..payload_at + entry.compressed_bytes];
            match lz4_decompress(edited, raw.len(), None) {
                Some((decoded, _)) if decoded == expected => {}
                _ => independent = false,
            }
        }
    }
    if independent {
        // (the entry now declares SM86; the container's visible size
        // follows, compacting a lone selected entry to the front
        // where the container held others it does not need)
        replacement[entry.offset + 28..entry.offset + 32].copy_from_slice(&86u32.to_le_bytes());
        let mut visible = (end - FATBIN_HEADER) as u64;
        if !single && !mixed {
            let entry_bytes = entry.end() - entry.offset;
            replacement.copy_within(entry.offset..entry.offset + entry_bytes, FATBIN_HEADER);
            visible = entry_bytes as u64;
        }
        replacement[8..16].copy_from_slice(&visible.to_le_bytes());
        return Ok(Some(replacement));
    }
    // (the digits ride LZ4 matches, not literals: rebuild the one
    // compressed image into its own slot, where it fits)
    if !single {
        return Err("retargeted PTX storage rebuild failed (digits shared in LZ4 matches)".into());
    }
    let nul = expected
        .iter()
        .position(|&b| b == 0)
        .ok_or("retargeted PTX storage rebuild failed")?;
    let raw2 = &expected[..=nul];
    let compressed = lz4_compress(raw2, entry.payload_bytes).ok_or("retargeted PTX storage rebuild failed")?;
    let payload_at = entry.payload_offset();
    replacement[payload_at..payload_at + entry.payload_bytes].fill(0);
    replacement[payload_at..payload_at + compressed.len()].copy_from_slice(&compressed);
    replacement[entry.offset + 16..entry.offset + 20].copy_from_slice(&(compressed.len() as u32).to_le_bytes());
    replacement[entry.offset + 28..entry.offset + 32].copy_from_slice(&86u32.to_le_bytes());
    replacement[entry.offset + 40..entry.offset + 48].copy_from_slice(&(entry.flags | 0x2000).to_le_bytes());
    replacement[entry.offset + 56..entry.offset + 64].copy_from_slice(&(raw2.len() as u64).to_le_bytes());
    let (entries2, _) = parse_fatbin(&replacement)?;
    if entries2.len() != 1 || entries2[0].arch != 86 || decode_ptx(&replacement, &entries2[0]).as_deref() != Some(raw2) {
        return Err("retargeted PTX storage rebuild failed".into());
    }
    Ok(Some(replacement))
}

/// Every fatbin container write the provider at `base` needs, as
/// (absolute address, replacement bytes) in scan order, with the
/// count of containers already carrying SM86. Err with the reason
/// where a container cannot be retargeted (nothing is written then:
/// the caller writes only a whole Ok list).
fn plan_ptx(base: usize) -> Result<(Vec<(usize, Vec<u8>)>, usize), String> {
    let (size, sections) = crate::dlss_unlock::image_sections(base).ok_or("the frame generation library is not a PE32+ image")?;
    // SAFETY: `size` bytes at `base` are the loaded provider image
    // the layout was read from; it stays loaded for the process.
    let image = unsafe { std::slice::from_raw_parts(base as *const u8, size) };
    let mut writes = Vec::new();
    let mut unchanged = 0usize;
    for &(start, end, chars) in &sections {
        // (readable, non-executable sections hold the containers)
        if chars & 0x4000_0000 == 0 || chars & 0x2000_0000 != 0 {
            continue;
        }
        let section = &image[start..end];
        let mut at = 0usize;
        while at + FATBIN_HEADER <= section.len() {
            if u32_at(section, at) != Some(FATBIN_MAGIC) || u16_at(section, at + 4) != Some(1) || u16_at(section, at + 6) != Some(16) {
                at += 1;
                continue;
            }
            let payload = u64_at(section, at + 8).unwrap_or(u64::MAX) as usize;
            if payload > MAX_FATBIN - FATBIN_HEADER || payload > section.len() - at - FATBIN_HEADER {
                return Err(format!("a fatbin header at RVA {:#x} points outside its section", start + at));
            }
            let span = &section[at..at + FATBIN_HEADER + payload];
            match retarget_container(span)? {
                Some(replacement) => writes.push((base + start + at, replacement)),
                None => unchanged += 1,
            }
            at += FATBIN_HEADER + payload;
        }
    }
    Ok((writes, unchanged))
}

/// NGX core's two architecture branch addresses (absolute), located
/// once in the loaded `nvngx_dlss.dll`.
#[derive(Clone, Copy)]
struct NgxSites {
    metadata: usize,
    create: usize,
}

/// The located NGX sites: found on the first ask where NGX core is
/// loaded and both patterns match exactly once with the tested
/// branch bytes, then kept. A miss is not cached: the first
/// set-options can run before Streamline loads NGX core (its cubins
/// load after it), and caching that miss left every later call
/// unflipped while frame generation still worked. A miss is warned
/// once.
fn ngx_sites() -> Option<NgxSites> {
    static SITES: Mutex<Option<NgxSites>> = Mutex::new(None);
    static LOGGED: AtomicBool = AtomicBool::new(false);
    if let Some(sites) = *SITES.lock().unwrap_or_else(|e| e.into_inner()) {
        return Some(sites);
    }
    match locate_ngx_sites() {
        Some(found) => {
            *SITES.lock().unwrap_or_else(|e| e.into_inner()) = Some(found);
            // (said once where an earlier miss was warned: the retry
            // landing is otherwise invisible in the log)
            if LOGGED.load(Ordering::Relaxed) {
                log::info!("DLSS RTX 30: NGX core arch branches located; set-options now flipped");
            }
            Some(found)
        }
        None => {
            if !LOGGED.swap(true, Ordering::Relaxed) {
                log::warn!(
                    "DLSS RTX 30: NGX core arch branches not located yet (nvngx_dlss.dll unloaded or patterns differ); set-options runs unflipped this call"
                );
            }
            None
        }
    }
}

/// One locate attempt ([`ngx_sites`]): None where NGX core is not
/// loaded (yet) or a pattern is not exactly one match with the
/// tested branch byte.
fn locate_ngx_sites() -> Option<NgxSites> {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    let name: Vec<u16> = "nvngx_dlss.dll".encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `name` is NUL-terminated and lives through the call.
    let handle = unsafe { GetModuleHandleW(name.as_ptr()) };
    if handle.is_null() {
        return None;
    }
    let base = handle as usize;
    let (size, sections) = crate::dlss_unlock::image_sections(base)?;
    let ranges: Vec<(usize, usize)> = sections
        .into_iter()
        .filter(|&(_, _, chars)| chars & 0x2000_0000 != 0)
        .map(|(start, end, _)| (start, end))
        .collect();
    // SAFETY: `size` bytes at `base` are the loaded NGX core image.
    let image = unsafe { std::slice::from_raw_parts(base as *const u8, size) };
    let meta = crate::dlss_unlock::find_unique_masked(image, &ranges, &NGX_METADATA_PATTERN, &NGX_METADATA_MASK)
        .filter(|&at| image[at + NGX_METADATA_BRANCH] == NGX_METADATA_ORIGINAL)?;
    let create = crate::dlss_unlock::find_unique_masked(image, &ranges, &NGX_CREATE_PATTERN, &NGX_CREATE_MASK)
        .filter(|&at| image[at + NGX_CREATE_BRANCH] == NGX_CREATE_ORIGINAL)?;
    Some(NgxSites {
        metadata: base + meta + NGX_METADATA_BRANCH,
        create: base + create + NGX_CREATE_BRANCH,
    })
}

/// Runs `call` (one `slDLSSGSetOptions`) with NGX core's two
/// architecture branches flipped unconditional, restoring them
/// after: the branches are crossed only around the call, under
/// Streamline's lock (`dlss.rs` holds it there), and only on an
/// RTX 30 card this spike prepared (else the call runs as-is). On
/// any card but those this is the call alone.
pub fn around_set_options<R>(call: impl FnOnce() -> R) -> R {
    if !APPLIED.load(Ordering::Relaxed) {
        return call();
    }
    let Some(sites) = ngx_sites() else {
        return call();
    };
    use crate::dlss_unlock::patch_bytes;
    let flipped = patch_bytes(sites.metadata, &[0xEB]).and_then(|()| patch_bytes(sites.create, &[0xEB]));
    if let Err(why) = flipped {
        log::warn!("DLSS RTX 30: flipping the NGX arch branches was refused: {why}; set-options runs unflipped");
        let _ = patch_bytes(sites.metadata, &[NGX_METADATA_ORIGINAL]);
        let _ = patch_bytes(sites.create, &[NGX_CREATE_ORIGINAL]);
        return call();
    }
    let result = call();
    if let Err(why) = patch_bytes(sites.metadata, &[NGX_METADATA_ORIGINAL]).and_then(|()| patch_bytes(sites.create, &[NGX_CREATE_ORIGINAL]))
    {
        log::warn!("DLSS RTX 30: restoring the NGX arch branches was refused: {why}");
    }
    result
}

/// NGX core's metadata branch pattern and mask (MFG-Unlocker,
/// `ampere_patterns.h`): a zero mask byte is a wildcard.
const NGX_METADATA_PATTERN: [u8; 59] = [
    0x41, 0x8B, 0x46, 0x10, 0x41, 0x8B, 0x97, 0x5C, 0x24, 0x00, 0x00, 0x3B, 0xC2, 0x7E, 0x31, 0x89, 0x54, 0x24, 0x28, 0x89, 0x44, 0x24,
    0x20, 0x4C, 0x8D, 0x0D, 0x58, 0xC0, 0x06, 0x00, 0x4C, 0x8D, 0x05, 0xB1, 0xBF, 0x06, 0x00, 0xBA, 0xDA, 0x05, 0x00, 0x00, 0x48, 0x8D,
    0x0D, 0x9D, 0xB1, 0x06, 0x00, 0xE8, 0xE8, 0xD5, 0x00, 0x00, 0xB8, 0x01, 0x00, 0xD0, 0xBA,
];
const NGX_METADATA_MASK: [u8; 59] = [
    0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
    0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0xFF, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF,
    0xFF, 0x00, 0x00, 0x00, 0x00, 0xFF, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
];
const NGX_METADATA_BRANCH: usize = 13;
const NGX_METADATA_ORIGINAL: u8 = 0x7E;
/// NGX core's create-validation branch pattern and mask (the same
/// source): crossed only around the set-options call above.
const NGX_CREATE_PATTERN: [u8; 57] = [
    0x8B, 0x84, 0xC6, 0xD0, 0x2E, 0x00, 0x00, 0x39, 0x41, 0x1C, 0x7D, 0x32, 0x4C, 0x8D, 0x0D, 0xD9, 0xD6, 0x04, 0x00, 0x4C, 0x8D, 0x05,
    0x72, 0xD6, 0x04, 0x00, 0xBA, 0xD5, 0x02, 0x00, 0x00, 0x48, 0x8D, 0x0D, 0x76, 0xCD, 0x04, 0x00, 0xE8, 0x91, 0x61, 0xFF, 0xFF, 0x90,
    0x48, 0x8B, 0xCB, 0xE8, 0x84, 0x2A, 0x00, 0x00, 0xBF, 0x0B, 0x00, 0xD0, 0xBA,
];
const NGX_CREATE_MASK: [u8; 57] = [
    0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF,
    0x00, 0x00, 0x00, 0x00, 0xFF, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0xFF, 0x00, 0x00, 0x00, 0x00, 0xFF,
    0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
];
const NGX_CREATE_BRANCH: usize = 10;
const NGX_CREATE_ORIGINAL: u8 = 0x7D;

#[cfg(test)]
mod tests {
    use super::{
        AVAILABILITY_BRANCH, AVAILABILITY_PATTERN, NGX_CREATE_BRANCH, NGX_CREATE_ORIGINAL, NGX_CREATE_PATTERN, NGX_METADATA_BRANCH,
        NGX_METADATA_ORIGINAL, NGX_METADATA_PATTERN, find_target_digits, lz4_compress, lz4_decompress, parse_fatbin, requirements_at,
        retarget_container, rtx30_predicate,
    };

    #[test]
    fn only_consumer_ampere_implementations_qualify() {
        for implementation in [2, 3, 4, 6, 7] {
            assert!(rtx30_predicate(0x170, implementation), "impl {implementation}");
        }
        // GA100 (0) and GA10B (0xB) excluded; impl 1 and 5 are not consumer RTX.
        for implementation in [0, 1, 5, 0xB] {
            assert!(!rtx30_predicate(0x170, implementation), "impl {implementation}");
        }
        assert!(!rtx30_predicate(0x190, 2));
        assert!(!rtx30_predicate(0x160, 2));
        assert!(!rtx30_predicate(0, 2));
    }

    #[test]
    fn branch_bytes_are_the_tested_conditionals() {
        assert_eq!(AVAILABILITY_PATTERN[AVAILABILITY_BRANCH], 0x75);
        assert_eq!(NGX_METADATA_PATTERN[NGX_METADATA_BRANCH], NGX_METADATA_ORIGINAL);
        assert_eq!(NGX_CREATE_PATTERN[NGX_CREATE_BRANCH], NGX_CREATE_ORIGINAL);
    }

    #[test]
    fn requirements_site_is_the_paired_arch_store() {
        let mut bytes = vec![0x90u8; 64];
        // mov dword [rsp+0xd4], 0x0B ; mov dword [rsp+0xd8], 0x190
        bytes[0..8].copy_from_slice(&[0xC7, 0x44, 0x24, 0xD4, 0x0B, 0, 0, 0]);
        bytes[16..24].copy_from_slice(&[0xC7, 0x44, 0x24, 0xD8, 0x90, 0x01, 0, 0]);
        assert_eq!(requirements_at(&bytes), Some(20));
        // a second arch store makes it ambiguous
        bytes[32..40].copy_from_slice(&[0xC7, 0x44, 0x24, 0xE0, 0x90, 0x01, 0, 0]);
        assert_eq!(requirements_at(&bytes), None);
        // without the feature store at disp-4 there is no pair
        let mut bytes = vec![0x90u8; 64];
        bytes[16..24].copy_from_slice(&[0xC7, 0x44, 0x24, 0xD8, 0x90, 0x01, 0, 0]);
        assert_eq!(requirements_at(&bytes), None);
        // and a feature store at the arch's own disp does not pair
        bytes[0..8].copy_from_slice(&[0xC7, 0x44, 0x24, 0xD8, 0x0B, 0, 0, 0]);
        assert_eq!(requirements_at(&bytes), None);
    }

    #[test]
    fn lz4_round_trips_and_refuses_too_small_a_slot() {
        let source: Vec<u8> = (0..5000).map(|i| b"abcdefgh"[i % 8]).collect();
        let compressed = lz4_compress(&source, 4096).expect("fits");
        let (decoded, _) = lz4_decompress(&compressed, source.len(), None).expect("decodes");
        assert_eq!(decoded, source);
        assert!(lz4_compress(&source, 16).is_none());
        assert!(lz4_decompress(&compressed[..compressed.len() - 1], source.len(), None).is_none());
    }

    #[test]
    fn target_digits_ignore_comments_and_strings() {
        let ptx = b".version 8.0\n// .target sm_89 in a comment\n.target sm_89\n.address_size 64\n.entry foo() { ret; }\n";
        let mut raw = ptx.to_vec();
        raw.push(0);
        let (digit, len) = find_target_digits(&raw, 89).expect("the real target");
        assert_eq!(&raw[digit..digit + len], b"89");
        // a second real .target is ambiguous
        let mut two = ptx.to_vec();
        two.extend_from_slice(b".target sm_89\n");
        two.push(0);
        assert!(find_target_digits(&two, 89).is_none());
        // no .entry, no retarget
        let mut no_entry = b".version 8.0\n.target sm_89\n.address_size 64\n".to_vec();
        no_entry.push(0);
        assert!(find_target_digits(&no_entry, 89).is_none());
        // garbage after the terminator is not PTX from the provider
        let mut dirty = raw.clone();
        dirty.push(1);
        assert!(find_target_digits(&dirty, 89).is_none());
    }

    /// One fatbin container holding `ptx` (NUL-ended by the caller)
    /// as its only entry, raw or LZ4-compressed, declaring `arch`.
    fn fatbin(ptx: &[u8], arch: u32, compressed: bool) -> Vec<u8> {
        let (stored, compressed_bytes, unpacked) = if compressed {
            let c = lz4_compress(ptx, 1 << 20).expect("fixture compresses");
            let mut stored = c.clone();
            while !stored.len().is_multiple_of(8) {
                stored.push(0);
            }
            (stored, c.len(), ptx.len())
        } else {
            let mut stored = ptx.to_vec();
            while !stored.len().is_multiple_of(8) {
                stored.push(0);
            }
            (stored, 0, ptx.len())
        };
        let payload = 64 + stored.len();
        let mut out = vec![0u8; 16 + payload];
        out[0..4].copy_from_slice(&0xBA55_ED50u32.to_le_bytes());
        out[4..6].copy_from_slice(&1u16.to_le_bytes());
        out[6..8].copy_from_slice(&16u16.to_le_bytes());
        out[8..16].copy_from_slice(&(payload as u64).to_le_bytes());
        let entry = 16;
        out[entry..entry + 2].copy_from_slice(&1u16.to_le_bytes());
        out[entry + 2..entry + 4].copy_from_slice(&0x101u16.to_le_bytes());
        out[entry + 4..entry + 8].copy_from_slice(&64u32.to_le_bytes());
        out[entry + 8..entry + 16].copy_from_slice(&(stored.len() as u64).to_le_bytes());
        out[entry + 16..entry + 20].copy_from_slice(&(compressed_bytes as u32).to_le_bytes());
        out[entry + 28..entry + 32].copy_from_slice(&arch.to_le_bytes());
        out[entry + 40..entry + 48].copy_from_slice(&0x41u64.to_le_bytes());
        out[entry + 56..entry + 64].copy_from_slice(&(unpacked as u64).to_le_bytes());
        out[entry + 64..entry + 64 + stored.len()].copy_from_slice(&stored);
        out
    }

    fn ptx_for(sm: u32) -> Vec<u8> {
        let mut text = format!(".version 8.0\n.target sm_{sm}\n.address_size 64\n.entry foo() {{ ret; }}\n").into_bytes();
        text.push(0);
        text
    }

    #[test]
    fn sm89_containers_retarget_to_sm86_in_place() {
        for compressed in [false, true] {
            let container = fatbin(&ptx_for(89), 89, compressed);
            let (entries, _) = parse_fatbin(&container).expect("parses");
            assert_eq!(entries.len(), 1);
            let replacement = retarget_container(&container).expect("retargets").expect("changed");
            assert_eq!(replacement.len(), container.len());
            let (entries, _) = parse_fatbin(&replacement).expect("replacement parses");
            assert_eq!(entries[0].arch, 86);
            let raw = super::decode_ptx(&replacement, &entries[0]).expect("decodes");
            assert!(raw.windows(5).any(|w| w == b"sm_86"), "compressed={compressed}: {raw:?}");
            assert!(!raw.windows(5).any(|w| w == b"sm_89"));
        }
    }

    #[test]
    fn containers_needing_nothing_stay_unchanged() {
        // already SM86: nothing to do
        let container = fatbin(&ptx_for(86), 86, false);
        assert!(matches!(retarget_container(&container), Ok(None)));
        // nothing above SM86 at all
        let container = fatbin(&ptx_for(80), 80, false);
        assert!(matches!(retarget_container(&container), Ok(None)));
    }

    #[test]
    fn unretargetable_containers_refuse() {
        // two .target directives: not the tested header shape
        let mut text = ptx_for(89);
        text.splice(text.len() - 1..text.len() - 1, b".target sm_89\n".iter().copied());
        let container = fatbin(&text, 89, false);
        assert!(retarget_container(&container).is_err());
        // not a fatbin at all
        assert!(retarget_container(&[0u8; 32]).is_err());
        // truncated payload
        let mut container = fatbin(&ptx_for(89), 89, false);
        container.truncate(40);
        assert!(retarget_container(&container).is_err());
    }
}
