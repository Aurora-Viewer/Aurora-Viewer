// SPDX-License-Identifier: GPL-3.0-or-later
//
// Runtime Authenticode and SHA-256 verification for user-supplied DLSS 5
// Neural Rendering DLLs loaded dynamically on Windows (`dlss_nr.rs`).

use std::io::Read;
use std::path::Path;

use sha2::{Digest, Sha256};

/// Opt-in escape hatch for local development (`AURORA_DLSS_ALLOW_UNVERIFIED=1`).
fn allow_unverified() -> bool {
    std::env::var("AURORA_DLSS_ALLOW_UNVERIFIED")
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

/// Computes the uppercase hex SHA-256 digest of `path` using a 64 KiB buffer.
fn file_sha256_hex(path: &Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| format!("read {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02X}");
    }
    Ok(hex)
}

/// Verifies that `path`'s SHA-256 matches `expected_hex` (case-insensitive).
fn verify_sha256(path: &Path, expected_hex: &str) -> Result<String, String> {
    let expected = expected_hex.trim();
    let actual = file_sha256_hex(path)?;
    if actual.eq_ignore_ascii_case(expected) {
        Ok(actual)
    } else {
        Err(format!("{} SHA-256 mismatch: got {actual}, expected {expected}", path.display()))
    }
}

/// Verifies that `path` carries a valid Windows Authenticode signature whose
/// signer organisation (`O=`, OID `2.5.4.10`) is `NVIDIA Corporation`.
///
/// Uses `WTD_REVOKE_NONE` so verification works offline without blocking on
/// network CRL/OCSP requests.
fn verify_nvidia_authenticode(path: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Security::Cryptography::{CERT_NAME_ATTR_TYPE, CertGetNameStringW};
    use windows_sys::Win32::Security::WinTrust::{
        WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_FILE_INFO, WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE,
        WTD_STATEACTION_VERIFY, WTD_UI_NONE, WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrust,
    };

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: wide.as_ptr(),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        dwStateAction: WTD_STATEACTION_VERIFY,
        ..Default::default()
    };
    data.Anonymous.pFile = &mut file;
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;

    // SAFETY: `data` and its pointers (`file`, `wide`) remain valid across both
    // `WinVerifyTrust` calls, and the opened state handle is always closed.
    unsafe {
        let status = WinVerifyTrust(std::ptr::null_mut(), &mut action, (&raw mut data).cast());
        let organisation = (status == 0)
            .then(|| {
                let provider = WTHelperProvDataFromStateData(data.hWVTStateData);
                let signer = if provider.is_null() {
                    std::ptr::null_mut()
                } else {
                    WTHelperGetProvSignerFromChain(provider, 0, 0, 0)
                };
                if signer.is_null() || (*signer).csCertChain == 0 {
                    return None;
                }
                let cert = (*(*signer).pasCertChain).pCert;
                let oid = c"2.5.4.10"; // szOID_ORGANIZATION_NAME
                let mut name = [0u16; 256];
                let n = CertGetNameStringW(
                    cert,
                    CERT_NAME_ATTR_TYPE,
                    0,
                    oid.as_ptr().cast(),
                    name.as_mut_ptr(),
                    name.len() as u32,
                );
                Some(String::from_utf16_lossy(&name[..(n as usize).saturating_sub(1)]))
            })
            .flatten();
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(std::ptr::null_mut(), &mut action, (&raw mut data).cast());

        match organisation {
            Some(o) if o == "NVIDIA Corporation" => Ok(()),
            Some(o) => Err(format!("signed by {o}, expected NVIDIA Corporation")),
            None if status != 0 => Err(format!("Authenticode check failed (0x{:08x})", status as u32)),
            None => Err(String::from("no signer certificate")),
        }
    }
}

/// Resolves an optional pinned SHA-256: runtime env var takes precedence over
/// compile-time `option_env!`.
fn pinned_sha256(runtime_env: &str, compile_time: Option<&'static str>) -> Option<String> {
    if let Ok(v) = std::env::var(runtime_env) {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
    }
    compile_time.map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
}

/// Verifies the DLSS 5 Neural Rendering DLL pair before `LoadLibraryExW`:
/// - `snippet_path` (`nvngx_dlssnr.dll`): must pass NVIDIA Authenticode, plus
///   optional compile-time or runtime SHA-256 pin (`AURORA_DLSS_NR_SHA256`).
/// - `fwd_path` (`nvngx.dll_dlssnr.dll`): open-source unsigned forwarder;
///   enforces optional compile-time (`AURORA_DLSS_FORWARDER_SHA256`) or runtime
///   (`AURORA_DLSS_NR_FORWARDER_SHA256`) SHA-256 pin and always logs its digest.
pub(crate) fn verify_dlss_nr_before_load(fwd_path: &Path, snippet_path: &Path) -> Result<(), String> {
    if allow_unverified() {
        log::warn!(
            "DLSS-NR: AURORA_DLSS_ALLOW_UNVERIFIED=1 set; skipping runtime signature/hash checks for {} and {}",
            fwd_path.display(),
            snippet_path.display()
        );
        return Ok(());
    }

    verify_nvidia_authenticode(snippet_path).map_err(|e| format!("{} failed NVIDIA Authenticode: {e}", snippet_path.display()))?;
    let snippet_sha = if let Some(pin) = pinned_sha256("AURORA_DLSS_NR_SHA256", option_env!("AURORA_DLSS_NR_SHA256")) {
        verify_sha256(snippet_path, &pin)?
    } else {
        file_sha256_hex(snippet_path)?
    };

    let fwd_sha = if let Some(pin) = pinned_sha256("AURORA_DLSS_NR_FORWARDER_SHA256", option_env!("AURORA_DLSS_FORWARDER_SHA256")) {
        verify_sha256(fwd_path, &pin)?
    } else {
        file_sha256_hex(fwd_path)?
    };

    log::info!(
        "DLSS-NR: verified {} (NVIDIA Authenticode OK, SHA-256 {snippet_sha}) and forwarder {} (SHA-256 {fwd_sha})",
        snippet_path.display(),
        fwd_path.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_known_vector() {
        let path = std::env::temp_dir().join(format!("aurora-dlss-verify-test-{}.bin", std::process::id()));
        std::fs::write(&path, b"abc").expect("write temp");
        let got = verify_sha256(&path, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let wrong = verify_sha256(&path, "0000000000000000000000000000000000000000000000000000000000000000");
        let _ = std::fs::remove_file(&path);
        assert!(got.is_ok(), "expected valid SHA-256 match, got {got:?}");
        assert!(wrong.is_err(), "expected SHA-256 mismatch to fail");
    }

    #[test]
    fn rejects_unsigned_dummy_dll() {
        let path = std::env::temp_dir().join(format!("aurora-dlss-unsigned-{}.dll", std::process::id()));
        std::fs::write(&path, b"MZ\x90\x00not-a-signed-nvidia-dll").expect("write dummy");
        let res = verify_nvidia_authenticode(&path);
        let _ = std::fs::remove_file(&path);
        assert!(res.is_err(), "unsigned dummy DLL must be rejected");
    }

    #[test]
    fn rejects_non_nvidia_signed_system_dll() {
        let kernel32 = Path::new(r"C:\Windows\System32\kernel32.dll");
        if !kernel32.is_file() {
            return;
        }
        let res = verify_nvidia_authenticode(kernel32);
        assert!(res.is_err(), "Microsoft-signed kernel32.dll must not pass NVIDIA check");
    }
}
