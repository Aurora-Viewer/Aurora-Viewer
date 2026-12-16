// The multi-frame unlock: on a card Streamline reports one generated
// frame for (an RTX 40), more frames asked than that are made possible
// by two in-memory patches in NVIDIA's own libraries, applied only when
// both libraries are the exact builds this viewer pins and each pattern
// matches exactly once; anything else is refused and the card's reported
// most is asked, as without the unlock.
//
// This patches libraries the user installed themselves (docs/DLSS.md).
// A build that ever distributes NVIDIA's files with permission must
// remove this unlock first: it would patch redistributed libraries past
// NVIDIA's hardware gate.
//
// The patch approach and both patterns follow MFG-Unlocker by
// Michael Robles (https://github.com/dashdogy/MFG-Unlocker), MIT:
//
//   MIT License
//
//   Copyright (c) 2026 Michael Robles
//
//   Permission is hereby granted, free of charge, to any person obtaining
//   a copy of this software and associated documentation files (the
//   "Software"), to deal in the Software without restriction, including
//   without limitation the rights to use, copy, modify, merge, publish,
//   distribute, sublicense, and/or sell copies of the Software, and to
//   permit persons to whom the Software is furnished to do so, subject to
//   the following conditions:
//
//   The above copyright notice and this permission notice shall be
//   included in all copies or substantial portions of the Software.
//
//   THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
//   EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
//   MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
//   IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
//   CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
//   TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
//   SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
//
// See NOTICE.md for this notice as it stands in MFG-Unlocker's LICENSE.

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};

/// The provider build the validator patch is tested on (`nvngx_dlssg.dll`
/// of the Streamline release `scripts/dlss-setup.ps1` pins).
pub(crate) const PROVIDER_VERSION: (u16, u16, u16, u16) = (310, 9, 16, 0);
/// The plugin build the clamp patch is tested on (`sl.dlss_g.dll` of the
/// same release).
pub(crate) const WRAPPER_VERSION: (u16, u16, u16, u16) = (2, 14, 16, 0);

/// The provider's frame-count gate: `test dl,dl; je <count == 1 check>`
/// (its target compares the count with 1), the fall-through loading the
/// compiled maximum. Patching the near branch to an unconditional jump
/// over its displacement lands on the fall-through whatever the byte
/// said; the count, index and profile-limit checks after it stay.
const GATE_PATTERN: [u8; 13] = [0x84, 0xD2, 0x0F, 0x84, 0x03, 0x01, 0x00, 0x00, 0xBE, 0x05, 0x00, 0x00, 0x00];
/// The gate with its two branch bytes already patched by this process
/// ([`apply_gate`]'s exchange at offset 2: `0F 84` becomes `EB 04`; a
/// second start in the same process finds it so, as the plugin clamp is
/// found already NOPed): validating it must not refuse.
const GATE_PATCHED: [u8; 13] = [0x84, 0xD2, 0xEB, 0x04, 0x03, 0x01, 0x00, 0x00, 0xBE, 0x05, 0x00, 0x00, 0x00];
/// The bytes at the gate's jump target: `cmp r8d, 1`.
const GATE_TARGET: [u8; 4] = [0x41, 0x83, 0xF8, 0x01];
/// `mov edx, 5` (the plugin's compiled maximum), the compare with the
/// requested count and the conditional move the patch turns to NOPs:
/// with them gone the compiled maximum stands.
const WRAPPER_PATTERN: [u8; 3] = [0x3B, 0xCA, 0x0F];
const WRAPPER_TAIL: [u8; 2] = [0x42, 0xD1];

/// Both patches are in, for this process (a loaded module is patched
/// once; Streamline restarting does not reload it).
static APPLIED: AtomicBool = AtomicBool::new(false);
/// A refusal was settled (a version, a path or a pattern): asking again
/// cannot change it in this process, so it is not retried each frame.
static REFUSED: AtomicBool = AtomicBool::new(false);
/// A patch could not be rolled back ([`apply`]): a library is left
/// half-patched, so Streamline must not start on it in this process.
static START_BLOCKED: AtomicBool = AtomicBool::new(false);

/// Make more generated frames than Streamline reports askable here, by
/// patching NVIDIA's libraries in memory (see the module's head): true
/// where both patches are in. Called before the first ask of more than
/// the reported most; a library not loaded yet is no refusal, the next
/// frame tries again. Where [`prepare`] already ran it only reports.
pub fn ensure() -> bool {
    if APPLIED.load(Ordering::Relaxed) {
        return true;
    }
    if REFUSED.load(Ordering::Relaxed) {
        return false;
    }
    settle(attempt_in_folder())
}

/// Loads both libraries from `dir` (Streamline's plugin folder) and
/// patches them, for [`crate::dlss`] to call just before `slInit` when
/// frame generation is wanted at the start: the plugin caches the
/// card's most generated frames when it starts, so a patch after that
/// (in [`ensure`]) comes too late for its cache, let alone its ask —
/// and with the cache raised from the start, a multiplier raised later
/// needs no restart. The libraries stay loaded for the process (their
/// references are deliberately never dropped): Streamline then loads
/// the same already-patched images.
pub fn prepare(dir: &str) -> bool {
    if APPLIED.load(Ordering::Relaxed) {
        return true;
    }
    if REFUSED.load(Ordering::Relaxed) {
        return false;
    }
    let folder = Path::new(dir);
    load(&folder.join("nvngx_dlssg.dll"), "nvngx_dlssg.dll", &PROVIDER_LOAD_LOGGED);
    load(&folder.join("sl.dlss_g.dll"), "sl.dlss_g.dll", &WRAPPER_LOAD_LOGGED);
    settle(attempt(folder))
}

/// Both patches are in, for this process ([`settle`]): the libraries
/// stay patched even where a device switch forgot the renderer's own
/// record of it, so Preferences reads this.
pub fn applied() -> bool {
    APPLIED.load(Ordering::Relaxed)
}

/// A refusal was settled this process (a version, a path or a pattern:
/// [`settle`]): asking again cannot change it, and Preferences stops
/// offering the unlocked most.
pub fn refused() -> bool {
    REFUSED.load(Ordering::Relaxed)
}

/// A patch is half in and could not be rolled back ([`START_BLOCKED`]):
/// Streamline must not start in this process, lest it read the pair
/// half-patched.
pub fn start_blocked() -> bool {
    START_BLOCKED.load(Ordering::Relaxed)
}

/// Whether both libraries in the DLSS folder are the tested builds
/// (their versions only, nothing loaded or patched): Preferences offers
/// the unlocked most from it before any patch could be in. False once a
/// refusal settled (a settled pattern failure is not retried by
/// restarting the choice in Preferences).
pub fn would_apply() -> bool {
    if refused() {
        return false;
    }
    static OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OK.get_or_init(|| {
        let Some(dir) = crate::dlss::folder_named() else {
            return false;
        };
        let folder = Path::new(&dir);
        file_version(&folder.join("nvngx_dlssg.dll")) == Some(PROVIDER_VERSION)
            && file_version(&folder.join("sl.dlss_g.dll")) == Some(WRAPPER_VERSION)
    })
}

/// One attempt's outcome, for [`settle`].
enum Attempt {
    /// Both patches are in.
    Applied,
    /// Settled against them (a version, a path or a pattern).
    Refused(String),
    /// A library is not loaded (yet): no refusal, ask again later.
    NotLoaded,
}

/// [`attempt`] in the DLSS folder, or not loaded where there is none.
fn attempt_in_folder() -> Attempt {
    match crate::dlss::folder_named() {
        Some(dir) => attempt(Path::new(&dir)),
        None => Attempt::NotLoaded,
    }
}

/// Both patches in the libraries `folder` holds, where both are loaded
/// from there.
fn attempt(folder: &Path) -> Attempt {
    let provider_path = folder.join("nvngx_dlssg.dll");
    let wrapper_path = folder.join("sl.dlss_g.dll");
    let (Some(provider), Some(wrapper)) = (
        module_at("nvngx_dlssg.dll", &provider_path),
        module_at("sl.dlss_g.dll", &wrapper_path),
    ) else {
        return Attempt::NotLoaded;
    };
    match apply(provider, &provider_path, wrapper, &wrapper_path) {
        Ok(()) => Attempt::Applied,
        Err(why) => Attempt::Refused(why),
    }
}

/// Records an attempt (logging it once), as [`ensure`] answers it.
fn settle(outcome: Attempt) -> bool {
    if APPLIED.load(Ordering::Relaxed) {
        return true;
    }
    if REFUSED.load(Ordering::Relaxed) {
        return false;
    }
    match outcome {
        Attempt::Applied => {
            APPLIED.store(true, Ordering::Relaxed);
            log::info!(
                "DLSS: multi frame generation unlocked here (NVIDIA's libraries patched in memory, \
                 experimental; no flip metering on this card, so pacing may be less even)"
            );
            true
        }
        Attempt::Refused(why) => {
            REFUSED.store(true, Ordering::Relaxed);
            if START_BLOCKED.load(Ordering::Relaxed) {
                log::warn!(
                    "DLSS: multi frame generation unlock refused here: {why}; NVIDIA's libraries are left half-patched, so Streamline is not started in this process"
                );
            } else {
                log::warn!("DLSS: multi frame generation unlock refused here: {why}; asking the frames NVIDIA reports");
            }
            false
        }
        Attempt::NotLoaded => APPLIED.load(Ordering::Relaxed),
    }
}

/// A missing provider library was logged already ([`load`]).
static PROVIDER_LOAD_LOGGED: AtomicBool = AtomicBool::new(false);
/// A missing plugin library was logged already ([`load`]).
static WRAPPER_LOAD_LOGGED: AtomicBool = AtomicBool::new(false);

/// Loads the library at `path` for the process's life (see
/// [`prepare`]); its handle is deliberately never freed. A library that
/// cannot be loaded is logged once (`logged` turns true) and left
/// unloaded: no refusal settles on it ([`attempt`] then reports it not
/// loaded, and the next ask tries again).
pub(crate) fn load(path: &Path, name: &str, logged: &AtomicBool) {
    use windows_sys::Win32::System::LibraryLoader::{LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW};
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is NUL-terminated and lives through the call. The
    // returned handle is leaked on purpose: the module must stay loaded
    // (and patched) for Streamline and NGX to use it.
    let handle = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
    if handle.is_null() && !logged.swap(true, Ordering::Relaxed) {
        log::warn!("DLSS: could not load {name} from the DLSS folder; multi frame generation stays as NVIDIA reports it");
    }
}

/// Both patches, each gated on its library's exact version and one
/// pattern match. Err with the reason, for the log.
fn apply(provider: usize, provider_path: &Path, wrapper: usize, wrapper_path: &Path) -> Result<(), String> {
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
    // Both sites are validated before either is written. Every write
    // is transactional: the bytes it replaced are kept, and a failure
    // anywhere (a patch, or the protection restore after one that
    // already landed) puts them all back; a rollback that fails leaves
    // a library half-patched and blocks the start ([`START_BLOCKED`]).
    let gate = gate_site(provider)?;
    let wrap = wrapper_site(wrapper)?;
    let gate_orig = snapshot(gate, 2);
    let mut written: Vec<(usize, Vec<u8>)> = Vec::new();
    match apply_gate(gate) {
        Ok(true) => written.push((gate, gate_orig)),
        Ok(false) => {}
        Err(why) => {
            // the exchange may have landed before its cleanup failed
            written.push((gate, gate_orig));
            if restore_all(&written).is_err() {
                START_BLOCKED.store(true, Ordering::Relaxed);
            }
            return Err(why);
        }
    }
    if let Some(wrap) = wrap {
        let wrap_orig = snapshot(wrap, 3);
        if let Err(why) = apply_wrapper(wrap) {
            written.push((wrap, wrap_orig));
            if restore_all(&written).is_err() {
                START_BLOCKED.store(true, Ordering::Relaxed);
            }
            return Err(why);
        }
    }
    Ok(())
}

/// The `len` bytes at `addr`, inside a loaded library image
/// [`gate_site`]/[`wrapper_site`] validated: what a rollback puts back.
fn snapshot(addr: usize, len: usize) -> Vec<u8> {
    // SAFETY: `addr..addr + len` is the validated patch site inside the
    // loaded image, which stays loaded for the process.
    unsafe { std::slice::from_raw_parts(addr as *const u8, len) }.to_vec()
}

/// Every write in `written` back to the bytes it replaced, last first;
/// Err with the first failure (the rest are still put back).
fn restore_all(written: &[(usize, Vec<u8>)]) -> Result<(), String> {
    let mut failed = None;
    for (addr, bytes) in written.iter().rev() {
        if let Err(why) = patch_bytes(*addr, bytes)
            && failed.is_none()
        {
            failed = Some(why);
        }
    }
    failed.map_or(Ok(()), Err)
}

pub(crate) fn version_text((a, b, c, d): (u16, u16, u16, u16)) -> String {
    format!("{a}.{b}.{c}.{d}")
}

/// The loaded module `name` based at the file `path` (the DLSS folder's
/// own copy, not one loaded from elsewhere), as a base address; None
/// while it is not loaded, or loaded from another file.
pub(crate) fn module_at(name: &str, path: &Path) -> Option<usize> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
    let name_w: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `name_w` is NUL-terminated and lives through the call;
    // GetModuleHandleW only reads it.
    let handle = unsafe { GetModuleHandleW(name_w.as_ptr()) };
    if handle.is_null() {
        return None;
    }
    let mut buf = vec![0u16; 1024];
    // SAFETY: `buf` is writable through its length; GetModuleFileNameW
    // writes at most that many wide characters and NUL-terminates.
    let len = unsafe { GetModuleFileNameW(handle, buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if len == 0 || len == buf.len() {
        return None;
    }
    buf.truncate(len);
    let loaded = PathBuf::from(OsString::from_wide(&buf));
    // (both canonicalized, so case and `\\?\` prefixes agree)
    let (loaded, wanted) = (std::fs::canonicalize(&loaded).ok()?, std::fs::canonicalize(path).ok()?);
    (loaded == wanted).then_some(handle as usize)
}

/// A file's version resource as (major, minor, build, revision); None
/// where it has none or it cannot be read.
pub(crate) fn file_version(path: &Path) -> Option<(u16, u16, u16, u16)> {
    use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW};
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut dummy = 0u32;
    // SAFETY: `wide` is NUL-terminated and lives through the calls.
    let size = unsafe { GetFileVersionInfoSizeW(wide.as_ptr(), &mut dummy) };
    if size == 0 {
        return None;
    }
    let mut info = vec![0u8; size as usize];
    // SAFETY: `info` holds `size` bytes from the size call on the same
    // file; nothing else writes it.
    let ok = unsafe { GetFileVersionInfoW(wide.as_ptr(), 0, size, info.as_mut_ptr().cast()) };
    if ok == 0 {
        return None;
    }
    let sub: Vec<u16> = "\\".encode_utf16().chain(std::iter::once(0)).collect();
    let (mut ptr, mut len) = (std::ptr::null_mut(), 0u32);
    // SAFETY: the version resource in `info` outlives the call; `ptr` and
    // `len` are its out-parameters.
    let ok = unsafe { VerQueryValueW(info.as_ptr().cast(), sub.as_ptr(), &mut ptr, &mut len) };
    if ok == 0 || ptr.is_null() || (len as usize) < std::mem::size_of::<VS_FIXEDFILEINFO>() {
        return None;
    }
    // SAFETY: `len` was checked to hold a VS_FIXEDFILEINFO at `ptr`,
    // which points into `info`, alive here.
    let fixed = unsafe { &*ptr.cast::<VS_FIXEDFILEINFO>() };
    Some((
        (fixed.dwFileVersionMS >> 16) as u16,
        fixed.dwFileVersionMS as u16,
        (fixed.dwFileVersionLS >> 16) as u16,
        fixed.dwFileVersionLS as u16,
    ))
}

/// A loaded PE32+ image's size and its executable sections' RVA ranges
/// (headers checked, ranges clamped to the image; the section table
/// must fit the first page, as every real image's does). None where the
/// image is not the PE32+ it claims to be.
fn image_layout(base: usize) -> Option<(usize, Vec<(usize, usize)>)> {
    // SAFETY: `base` is a loaded module's base; its header page is
    // committed. Reads stay in that page (the NT headers and the whole
    // section table are required to fit it).
    let bytes = unsafe { std::slice::from_raw_parts(base as *const u8, 4096) };
    parse_layout(bytes)
}

/// Every section of the loaded image at `base` as (start, end,
/// characteristics), clamped to the image size; None where it is not
/// the PE32+ [`image_layout`] accepts. For the RTX 30 spike's data
/// section scan beside this module's executable ranges.
pub(crate) fn image_sections(base: usize) -> Option<(usize, Vec<(usize, usize, u32)>)> {
    // SAFETY: as in `image_layout`.
    let bytes = unsafe { std::slice::from_raw_parts(base as *const u8, 4096) };
    parse_sections(bytes)
}

/// [`image_layout`]'s parse, over a header slice (for the tests).
fn parse_layout(bytes: &[u8]) -> Option<(usize, Vec<(usize, usize)>)> {
    let (size, sections) = parse_sections(bytes)?;
    Some((
        size,
        sections
            .into_iter()
            .filter(|&(_, _, chars)| chars & 0x2000_0000 != 0)
            .map(|(va, end, _)| (va, end))
            .collect(),
    ))
}

/// [`parse_layout`]'s header parse without the executable filter: the
/// image size and every section's clamped RVA range with its
/// characteristics.
fn parse_sections(bytes: &[u8]) -> Option<(usize, Vec<(usize, usize, u32)>)> {
    let u16_at = |off: usize| -> Option<u16> { bytes.get(off..off + 2).map(|s| u16::from_le_bytes([s[0], s[1]])) };
    let u32_at = |off: usize| -> Option<u32> { bytes.get(off..off + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]])) };
    if u16_at(0)? != 0x5A4D {
        return None;
    }
    let nt = u32_at(0x3C)? as usize;
    if nt == 0 || nt > 0x1000 || u32_at(nt)? != 0x0000_4550 {
        return None;
    }
    let sections = u16_at(nt + 6)? as usize;
    let optional_size = u16_at(nt + 20)? as usize;
    if sections == 0 || sections > 96 || u16_at(nt + 24)? != 0x20B {
        return None;
    }
    let size = u32_at(nt + 24 + 56)? as usize;
    if size == 0 {
        return None;
    }
    let table = nt + 24 + optional_size;
    let mut ranges = Vec::new();
    for i in 0..sections {
        let at = table + i * 40;
        let (vsize, va, raw, chars) = (
            u32_at(at + 8)? as usize,
            u32_at(at + 12)? as usize,
            u32_at(at + 16)? as usize,
            u32_at(at + 36)?,
        );
        if va < size {
            ranges.push((va, (va + vsize.max(raw)).min(size), chars));
        }
    }
    Some((size, ranges))
}

/// The one offset `pattern` (masked by `mask`: a zero mask byte is
/// a wildcard) occurs at in `ranges` of `image`, as an RVA; None where
/// it occurs none or more than once, as [`find_unique`].
pub(crate) fn find_unique_masked(image: &[u8], ranges: &[(usize, usize)], pattern: &[u8], mask: &[u8]) -> Option<usize> {
    if pattern.is_empty() || pattern.len() != mask.len() {
        return None;
    }
    let mut found = None;
    for &(start, end) in ranges {
        let end = end.min(image.len());
        if start >= end || pattern.len() > end - start {
            continue;
        }
        for (i, w) in image[start..end].windows(pattern.len()).enumerate() {
            let matched = w.iter().zip(pattern.iter()).zip(mask.iter()).all(|((&b, &p), &m)| m == 0 || b == p);
            if matched && found.is_some() {
                return None;
            }
            if matched {
                found = Some(start + i);
            }
        }
    }
    found
}

/// The one offset `pattern` occurs at in the executable ranges of
/// `image`, as an RVA; None where it occurs none or more than once
/// (ambiguity never selects the first match).
fn find_unique(image: &[u8], ranges: &[(usize, usize)], pattern: &[u8]) -> Option<usize> {
    let mut found = None;
    for &(start, end) in ranges {
        let end = end.min(image.len());
        if start >= end || pattern.is_empty() || pattern.len() > end - start {
            continue;
        }
        for (i, w) in image[start..end].windows(pattern.len()).enumerate() {
            if w == pattern {
                if found.is_some() {
                    return None;
                }
                found = Some(start + i);
            }
        }
    }
    found
}

/// The one wrapper clamp in the executable ranges: `mov edx, imm32`
/// with the compiled maximum 5, `cmp edx, ecx`, and the conditional
/// move (or its NOPs where already patched). None where it is not
/// exactly one.
fn find_wrapper(image: &[u8], ranges: &[(usize, usize)]) -> Option<usize> {
    let mut found = None;
    for &(start, end) in ranges {
        let end = end.min(image.len());
        if start >= end || end - start < 10 {
            continue;
        }
        for i in start..=end - 10 {
            let w = &image[i..i + 10];
            if w[0] != 0xBA || u32::from_le_bytes([w[1], w[2], w[3], w[4]]) != 5 {
                continue;
            }
            let original = w[5..8] == WRAPPER_PATTERN && w[8..10] == WRAPPER_TAIL;
            let patched = w[5..7] == WRAPPER_PATTERN[..2] && w[7..10] == [0x90, 0x90, 0x90];
            if original || patched {
                if found.is_some() {
                    return None;
                }
                found = Some(i);
            }
        }
    }
    found
}

/// Make `len` bytes at `addr` writable, returning the protection to
/// restore. Err with the Win32 error where the change was refused.
pub(crate) fn writable(addr: usize, len: usize) -> Result<u32, String> {
    use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
    let mut old = 0u32;
    // SAFETY: `addr`/`len` name bytes inside a loaded module (checked by
    // the scan); the protection is restored by `restore` on every path.
    let ok = unsafe { VirtualProtect(addr as *const std::ffi::c_void, len, PAGE_EXECUTE_READWRITE, &mut old) };
    if ok == 0 {
        // SAFETY: last-error read right after the failed call.
        let e = unsafe { windows_sys::Win32::Foundation::GetLastError() };
        return Err(format!("VirtualProtect refused ({e})"));
    }
    Ok(old)
}

/// Restore a protection `writable` changed, flush the instruction
/// cache there (the bytes changed are code). Err where either cleanup
/// was refused: handing Streamline a page whose protection or cache
/// is not settled is no success to report.
pub(crate) fn restore(addr: usize, len: usize, old: u32) -> Result<(), String> {
    use windows_sys::Win32::System::{Diagnostics::Debug::FlushInstructionCache, Memory::VirtualProtect, Threading::GetCurrentProcess};
    let mut prev = 0u32;
    // SAFETY: same checked range as in `writable`; `old` is the
    // protection it replaced, `prev` is writable through its length.
    let ok = unsafe { VirtualProtect(addr as *const std::ffi::c_void, len, old, &mut prev) };
    if ok == 0 {
        // SAFETY: last-error read right after the failed call.
        let e = unsafe { windows_sys::Win32::Foundation::GetLastError() };
        return Err(format!("restoring a page protection was refused ({e})"));
    }
    // SAFETY: the flushed range is the checked range just patched.
    let flushed = unsafe { FlushInstructionCache(GetCurrentProcess(), addr as *const std::ffi::c_void, len) };
    if flushed == 0 {
        // SAFETY: last-error read right after the failed call.
        let e = unsafe { windows_sys::Win32::Foundation::GetLastError() };
        return Err(format!("flushing the instruction cache was refused ({e})"));
    }
    Ok(())
}

/// The provider gate's branch offset in `image` (the module head),
/// checked against the tested gate and its jump target, aligned for
/// its two-byte patch. Err with the reason where the match is not
/// exactly the tested one. Pure, for the tests and for validating both
/// sites before either is written ([`apply`]).
fn gate_at(image: &[u8], ranges: &[(usize, usize)]) -> Result<usize, String> {
    let at = find_unique(image, ranges, &GATE_PATTERN)
        .or_else(|| find_unique(image, ranges, &GATE_PATCHED))
        .ok_or("the frame generation library's count gate was not found exactly once")?;
    let disp = i32::from_le_bytes([image[at + 4], image[at + 5], image[at + 6], image[at + 7]]);
    let target = at as i64 + 8 + i64::from(disp);
    let checked = (0..=image.len() as i64).contains(&target) && image.len() - target as usize >= 4;
    if !checked || image[target as usize..target as usize + 4] != GATE_TARGET {
        return Err("the count gate's check is not the tested one".into());
    }
    // (the two patched bytes must be one aligned atomic store)
    if (at + 2) % 2 != 0 {
        return Err("the count gate is not aligned for its patch".into());
    }
    Ok(at + 2)
}

/// The provider gate's patch address in the loaded library at `base`
/// ([`gate_at`] there). Nothing is written.
fn gate_site(base: usize) -> Result<usize, String> {
    let (size, ranges) = image_layout(base).ok_or("the frame generation library is not a PE32+ image")?;
    // SAFETY: `base` with `size` bytes is the loaded image the layout
    // was read from; it stays loaded (the viewer holds Streamline open).
    let image = unsafe { std::slice::from_raw_parts(base as *const u8, size) };
    Ok(base + gate_at(image, &ranges)?)
}

/// The provider's gate patch at `addr` ([`gate_site`]): the near branch
/// becomes an unconditional jump over its displacement. Ok(true) where
/// the bytes changed here, Ok(false) where they already were the
/// patch's. Err with the reason where the patch or its cleanup could
/// not be made.
fn apply_gate(addr: usize) -> Result<bool, String> {
    let old = writable(addr, 2)?;
    // SAFETY: `addr` is the aligned branch inside the loaded image,
    // just made writable; the exchange is one aligned 2-byte store, so
    // no thread can see half the patch. The old bytes were the pattern's.
    let cell = unsafe { &*(addr as *mut AtomicU16) };
    let r = cell.compare_exchange(0x840F, 0x04EB, Ordering::AcqRel, Ordering::Acquire);
    let restored = restore(addr, 2, old);
    match r {
        Ok(_) => restored.map(|()| true),
        Err(0x04EB) => restored.map(|()| false), // already patched
        Err(_) => Err("the count gate changed under its patch".into()),
    }
}

/// The plugin clamp's patch address in the loaded plugin at `base`,
/// or None where the clamp already is the patch's NOPs. Err where the
/// clamp is not exactly the tested one. Nothing is written.
fn wrapper_site(base: usize) -> Result<Option<usize>, String> {
    let (size, ranges) = image_layout(base).ok_or("the Streamline plugin is not a PE32+ image")?;
    // SAFETY: as in `gate_site`.
    let image = unsafe { std::slice::from_raw_parts(base as *const u8, size) };
    let at = find_wrapper(image, &ranges).ok_or("the plugin's frame clamp was not found exactly once")?;
    if image[at + 7..at + 10] == [0x90, 0x90, 0x90] {
        return Ok(None); // already patched
    }
    Ok(Some(base + at + 7))
}

/// The plugin clamp patch at `addr` ([`wrapper_site`]): the conditional
/// move becomes NOPs. Err where the patch or its cleanup could not be
/// made.
fn apply_wrapper(addr: usize) -> Result<(), String> {
    patch_bytes(addr, &[0x90, 0x90, 0x90])
}

/// `bytes` written at `addr` ([`writable`]'s range), with the page
/// protection restored and the instruction cache flushed checked
/// ([`restore`]); Err with the reason where any step was refused.
pub(crate) fn patch_bytes(addr: usize, bytes: &[u8]) -> Result<(), String> {
    let old = writable(addr, bytes.len())?;
    // SAFETY: `addr` is inside the loaded plugin image, just made
    // writable; the patch bytes replace the conditional move. The
    // plugin runs that code only for frame generation options and
    // state, which no frame has asked yet (the first ask follows).
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), addr as *mut u8, bytes.len());
    }
    restore(addr, bytes.len(), old)
}

#[cfg(test)]
mod tests {
    use super::{GATE_PATCHED, GATE_PATTERN, GATE_TARGET, find_unique, find_wrapper, gate_at, parse_layout};

    /// A minimal PE32+ header page: image `size`, sections as (RVA,
    /// virtual size, characteristics).
    fn header(size: u32, sections: &[(u32, u32, u32)]) -> Vec<u8> {
        let mut b = vec![0u8; 4096];
        let put16 = |b: &mut [u8], off: usize, v: u16| b[off..off + 2].copy_from_slice(&v.to_le_bytes());
        let put32 = |b: &mut [u8], off: usize, v: u32| b[off..off + 4].copy_from_slice(&v.to_le_bytes());
        put16(&mut b, 0, 0x5A4D);
        let nt = 0x80usize;
        put32(&mut b, 0x3C, nt as u32);
        put32(&mut b, nt, 0x4550);
        put16(&mut b, nt + 6, sections.len() as u16);
        put16(&mut b, nt + 20, 240);
        put16(&mut b, nt + 24, 0x20B);
        put32(&mut b, nt + 24 + 56, size);
        let table = nt + 24 + 240;
        for (i, &(va, vsize, chars)) in sections.iter().enumerate() {
            let at = table + i * 40;
            put32(&mut b, at + 8, vsize);
            put32(&mut b, at + 12, va);
            put32(&mut b, at + 16, vsize);
            put32(&mut b, at + 36, chars);
        }
        b
    }

    const EXEC: u32 = 0x2000_0000;
    const DATA: u32 = 0x4000_0000;

    #[test]
    fn layout_reads_only_executable_sections() {
        let b = header(0x3000, &[(0x1000, 0x1000, EXEC), (0x2000, 0x1000, DATA)]);
        assert_eq!(parse_layout(&b), Some((0x3000, vec![(0x1000, 0x2000)])));
        assert_eq!(parse_layout(&vec![0u8; 4096]), None);
    }

    #[test]
    fn gate_pattern_must_be_unique_in_executable_ranges() {
        let mut b = header(0x3000, &[(0x1000, 0x1000, EXEC), (0x2000, 0x1000, DATA)]);
        b.resize(0x3000, 0);
        let ranges = [(0x1000, 0x2000)];
        assert_eq!(find_unique(&b, &ranges, &GATE_PATTERN), None);
        b[0x1010..0x1010 + 13].copy_from_slice(&GATE_PATTERN);
        assert_eq!(find_unique(&b, &ranges, &GATE_PATTERN), Some(0x1010));
        b[0x1100..0x1100 + 13].copy_from_slice(&GATE_PATTERN);
        assert_eq!(find_unique(&b, &ranges, &GATE_PATTERN), None);
        // in a data section it is not seen at all
        let mut b = header(0x3000, &[(0x1000, 0x1000, EXEC), (0x2000, 0x1000, DATA)]);
        b.resize(0x3000, 0);
        b[0x2010..0x2010 + 13].copy_from_slice(&GATE_PATTERN);
        assert_eq!(find_unique(&b, &ranges, &GATE_PATTERN), None);
    }

    #[test]
    fn wrapper_clamp_is_the_compiled_five() {
        let mut b = header(0x3000, &[(0x1000, 0x1000, EXEC)]);
        b.resize(0x3000, 0);
        let ranges = [(0x1000, 0x2000)];
        let clamp: [u8; 10] = [0xBA, 5, 0, 0, 0, 0x3B, 0xCA, 0x0F, 0x42, 0xD1];
        b[0x1020..0x102A].copy_from_slice(&clamp);
        assert_eq!(find_wrapper(&b, &ranges), Some(0x1020));
        // already patched
        b[0x1027..0x102A].copy_from_slice(&[0x90, 0x90, 0x90]);
        assert_eq!(find_wrapper(&b, &ranges), Some(0x1020));
        // another compiled maximum is not this plugin's clamp
        let mut other = clamp;
        other[1] = 3;
        let mut b = header(0x3000, &[(0x1000, 0x1000, EXEC)]);
        b.resize(0x3000, 0);
        b[0x1020..0x102A].copy_from_slice(&other);
        assert_eq!(find_wrapper(&b, &ranges), None);
    }

    #[test]
    fn gate_site_is_the_tested_gate_and_its_check() {
        let ranges = [(0x1000, 0x2000)];
        let mut b = header(0x3000, &[(0x1000, 0x1000, EXEC)]);
        b.resize(0x3000, 0);
        assert!(gate_at(&b, &ranges).is_err());
        // the pattern's displacement lands on the target check
        b[0x1010..0x1010 + 13].copy_from_slice(&GATE_PATTERN);
        b[0x111B..0x111B + 4].copy_from_slice(&GATE_TARGET);
        assert_eq!(gate_at(&b, &ranges), Ok(0x1012));
        // already patched by this process (a second start): still the
        // site. The patched bytes are the writer's exchange at the
        // branch (`apply_gate`: `0F 84` at offset 2 becomes `EB 04`),
        // produced here as the writer produces them.
        let mut patched = GATE_PATTERN;
        patched[2] = 0xEB;
        patched[3] = 0x04;
        assert_eq!(patched, GATE_PATCHED);
        b[0x1010..0x1010 + 13].copy_from_slice(&patched);
        assert_eq!(gate_at(&b, &ranges), Ok(0x1012));
        // without the tested check at the target, no site
        let mut b = header(0x3000, &[(0x1000, 0x1000, EXEC)]);
        b.resize(0x3000, 0);
        b[0x1010..0x1010 + 13].copy_from_slice(&GATE_PATTERN);
        assert!(gate_at(&b, &ranges).is_err());
        // unaligned for its two-byte patch, no site either
        let mut b = header(0x3000, &[(0x1000, 0x1000, EXEC)]);
        b.resize(0x3000, 0);
        b[0x1011..0x1011 + 13].copy_from_slice(&GATE_PATTERN);
        b[0x111C..0x111C + 4].copy_from_slice(&GATE_TARGET);
        assert!(gate_at(&b, &ranges).is_err());
    }
}
