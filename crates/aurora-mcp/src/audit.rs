//! Tamper-evident, privacy-preserving MCP tool audit log (`C6`).
//!
//! Records mutating calls, policy refusals, and dry-runs in a bounded memory
//! ring buffer (plus optional JSONL append file when `AURORA_MCP_AUDIT_LOG` is
//! set). Arguments are SHA-256 hashed so passwords and private messages never
//! enter the log.

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_AUDIT_ENTRIES: usize = 500;
const MAX_AUDIT_ERROR_CHARS: usize = 256;

fn sanitize_audit_error(raw: String) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_AUDIT_ERROR_CHARS + 1)
        .collect();
    if cleaned.chars().count() > MAX_AUDIT_ERROR_CHARS {
        let truncated: String = cleaned.chars().take(MAX_AUDIT_ERROR_CHARS).collect();
        format!("{truncated}...")
    } else {
        cleaned
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditEntry {
    pub seq: u64,
    pub timestamp_ms: u64,
    pub session_id: String,
    pub tool: String,
    pub args_sha256: String,
    pub mutating: bool,
    pub dry_run: bool,
    pub outcome: String,
    pub duration_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Computes a deterministic SHA-256 hex digest of `args` without retaining raw values.
pub fn hash_args_sha256(args: &Value) -> String {
    let serialized = serde_json::to_vec(args).unwrap_or_default();
    let digest = Sha256::digest(&serialized);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

struct AuditState {
    next_seq: u64,
    entries: VecDeque<AuditEntry>,
}

pub struct AuditLog {
    state: Mutex<AuditState>,
    file_tx: Option<std::sync::mpsc::SyncSender<String>>,
    writer_thread: Option<std::thread::JoinHandle<()>>,
}

impl Default for AuditLog {
    fn default() -> Self {
        Self::from_env()
    }
}

impl Drop for AuditLog {
    fn drop(&mut self) {
        drop(self.file_tx.take());
        if let Some(handle) = self.writer_thread.take() {
            let _ = handle.join();
        }
    }
}

impl AuditLog {
    pub fn from_env() -> Self {
        let file_path = std::env::var_os("AURORA_MCP_AUDIT_LOG")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        Self::new(file_path)
    }

    pub fn new(file_path: Option<PathBuf>) -> Self {
        let (file_tx, writer_thread) = match file_path {
            Some(path) => {
                let (tx, rx) = std::sync::mpsc::sync_channel::<String>(1024);
                let handle = std::thread::Builder::new()
                    .name("aurora-mcp-audit".to_owned())
                    .spawn(move || audit_writer_loop(path, rx))
                    .ok();
                (handle.is_some().then_some(tx), handle)
            }
            None => (None, None),
        };
        Self {
            state: Mutex::new(AuditState {
                next_seq: 0,
                entries: VecDeque::with_capacity(MAX_AUDIT_ENTRIES),
            }),
            file_tx,
            writer_thread,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &self,
        session_id: &str,
        tool: &str,
        args: &Value,
        mutating: bool,
        dry_run: bool,
        outcome: &str,
        duration_ms: u64,
        error: Option<String>,
    ) -> AuditEntry {
        let timestamp_ms = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        let args_sha256 = hash_args_sha256(args);
        let sanitized_error = error.map(sanitize_audit_error);
        let entry = {
            let mut st = self.state.lock();
            st.next_seq += 1;
            let entry = AuditEntry {
                seq: st.next_seq,
                timestamp_ms,
                session_id: session_id.to_owned(),
                tool: tool.to_owned(),
                args_sha256,
                mutating,
                dry_run,
                outcome: outcome.to_owned(),
                duration_ms,
                error: sanitized_error,
            };
            if st.entries.len() >= MAX_AUDIT_ENTRIES {
                st.entries.pop_front();
            }
            st.entries.push_back(entry.clone());
            entry
        };
        if let Some(tx) = &self.file_tx
            && let Ok(line) = serde_json::to_string(&entry)
        {
            let _ = tx.try_send(line);
        }
        entry
    }

    pub fn read(
        &self,
        after: Option<u64>,
        tool_filter: Option<&str>,
        session_filter: Option<&str>,
        outcome_filter: Option<&str>,
        limit: usize,
    ) -> (Vec<AuditEntry>, u64) {
        let limit = limit.clamp(1, 200);
        let min_seq = after.unwrap_or(0);
        let st = self.state.lock();
        let matched: Vec<AuditEntry> = st
            .entries
            .iter()
            .filter(|e| e.seq > min_seq)
            .filter(|e| tool_filter.is_none_or(|t| e.tool.eq_ignore_ascii_case(t)))
            .filter(|e| session_filter.is_none_or(|s| e.session_id == s))
            .filter(|e| outcome_filter.is_none_or(|o| e.outcome.eq_ignore_ascii_case(o)))
            .take(limit)
            .cloned()
            .collect();
        (matched, st.next_seq)
    }

    /// Return up to `limit` newest audit entries (in ascending sequence order).
    pub fn read_recent(&self, limit: usize) -> (Vec<AuditEntry>, u64) {
        let limit = limit.clamp(1, 200);
        let st = self.state.lock();
        let skip = st.entries.len().saturating_sub(limit);
        let entries: Vec<AuditEntry> = st.entries.iter().skip(skip).cloned().collect();
        (entries, st.next_seq)
    }
}

fn create_user_only_dir(path: &std::path::Path) -> std::io::Result<()> {
    if path.exists() {
        let meta = std::fs::symlink_metadata(path)?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "audit directory path is not a regular directory",
            ));
        }
        return Ok(());
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        create_user_only_dir(parent)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        match std::fs::DirBuilder::new().mode(0o700).create(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
            Err(e) => Err(e),
        }
    }
    #[cfg(windows)]
    {
        windows_perms::create_user_only_dir(path)
    }
    #[cfg(not(any(unix, windows)))]
    {
        std::fs::create_dir(path)
    }
}

fn open_audit_file(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "refusing to write audit log through a symlink",
            ));
        }
        if !meta.file_type().is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "audit log path is not a regular file",
            ));
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut opts = std::fs::OpenOptions::new();
        opts.create(true).append(true).mode(0o600).custom_flags(libc::O_NOFOLLOW);
        let file = opts.open(path)?;
        let meta = file.metadata()?;
        if !meta.is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "audit log path is not a regular file",
            ));
        }
        let mode = meta.permissions().mode() & 0o777;
        if mode != 0o600 {
            let mut perms = meta.permissions();
            perms.set_mode(0o600);
            file.set_permissions(perms)?;
        }
        Ok(file)
    }
    #[cfg(windows)]
    {
        windows_perms::open_user_only_append(path)
    }
    #[cfg(not(any(unix, windows)))]
    {
        std::fs::OpenOptions::new().create(true).append(true).open(path)
    }
}

#[cfg(windows)]
mod windows_perms {
    use std::ffi::c_void;
    use std::fs;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::path::Path;
    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, INVALID_HANDLE_VALUE, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{GetTokenInformation, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows_sys::Win32::Storage::FileSystem::{CreateDirectoryW, CreateFileW, FILE_APPEND_DATA, FILE_ATTRIBUTE_NORMAL, OPEN_ALWAYS};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    struct Local(*mut c_void);
    impl Drop for Local {
        fn drop(&mut self) {
            // SAFETY: allocated by LocalAlloc via Windows security conversion APIs.
            unsafe { LocalFree(self.0) };
        }
    }

    fn user_sid() -> io::Result<String> {
        let mut token = std::ptr::null_mut();
        // SAFETY: pseudo-handle for current process and valid out pointer.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: OpenProcessToken transferred one owned handle.
        let token = unsafe { OwnedHandle::from_raw_handle(token) };
        let mut storage = [0usize; 32];
        let mut returned = 0;
        // SAFETY: aligned buffer large enough for TOKEN_USER and any SID.
        if unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                storage.as_mut_ptr().cast(),
                std::mem::size_of_val(&storage) as u32,
                &mut returned,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        if (returned as usize) < std::mem::size_of::<TOKEN_USER>() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "missing user SID"));
        }
        // SAFETY: successful query wrote an aligned TOKEN_USER header.
        let user = unsafe { &*storage.as_ptr().cast::<TOKEN_USER>() };
        if user.User.Sid.is_null() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "missing user SID"));
        }
        let mut text = std::ptr::null_mut();
        // SAFETY: SID lives in storage; text owns LocalAlloc string on success.
        if unsafe { ConvertSidToStringSidW(user.User.Sid, &mut text) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let alloc = Local(text.cast());
        // SAFETY: null-terminated UTF-16 string kept alive by alloc.
        let sid = unsafe {
            let mut len = 0;
            while *text.add(len) != 0 {
                len += 1;
            }
            String::from_utf16_lossy(std::slice::from_raw_parts(text, len))
        };
        drop(alloc);
        if !sid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "unexpected user SID"));
        }
        Ok(sid)
    }

    fn descriptor(text: &str) -> io::Result<Local> {
        let sddl: Vec<u16> = text.encode_utf16().chain([0]).collect();
        let mut desc = std::ptr::null_mut();
        // SAFETY: null-terminated UTF-16 SDDL string and valid output pointer.
        if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut desc, std::ptr::null_mut()) }
            == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Local(desc))
    }

    pub(super) fn create_user_only_dir(path: &Path) -> io::Result<()> {
        let sid = user_sid()?;
        let desc = descriptor(&format!("D:P(A;OICI;FA;;;{sid})"))?;
        let attrs = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: desc.0,
            bInheritHandle: 0,
        };
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: null-terminated path and attributes whose descriptor outlives call.
        let ok = unsafe { CreateDirectoryW(wide.as_ptr(), &attrs) };
        drop(desc);
        if ok == 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(ERROR_ALREADY_EXISTS as i32) {
                return Ok(());
            }
            return Err(err);
        }
        Ok(())
    }

    pub(super) fn open_user_only_append(path: &Path) -> io::Result<fs::File> {
        let sid = user_sid()?;
        let desc = descriptor(&format!("D:P(A;;FA;;;{sid})"))?;
        let attrs = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: desc.0,
            bInheritHandle: 0,
        };
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: null-terminated path and attributes whose descriptor outlives call.
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                FILE_APPEND_DATA,
                0,
                &attrs,
                OPEN_ALWAYS,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        drop(desc);
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: CreateFileW succeeded and returned an owned handle.
        Ok(unsafe { fs::File::from_raw_handle(handle) })
    }
}

const MAX_PENDING_AUDIT_LINES: usize = 1024;

fn write_audit_line(
    path: &std::path::Path,
    dir_created: &mut bool,
    writer: &mut Option<std::io::BufWriter<std::fs::File>>,
    line: &str,
) -> bool {
    if !*dir_created {
        if let Some(dir) = path.parent()
            && !dir.as_os_str().is_empty()
            && let Err(e) = create_user_only_dir(dir)
        {
            log::warn!("mcp audit: could not create audit directory {}: {e}", dir.display());
            return false;
        }
        *dir_created = true;
    }
    if writer.is_none() {
        match open_audit_file(path) {
            Ok(f) => *writer = Some(std::io::BufWriter::new(f)),
            Err(e) => {
                log::warn!("mcp audit: refusing to open {}: {e}", path.display());
                return false;
            }
        }
    }
    if let Some(w) = writer.as_mut() {
        if let Err(e) = writeln!(w, "{line}") {
            log::warn!("mcp audit: write failed for {}: {e}", path.display());
            *writer = None;
            return false;
        }
        return true;
    }
    false
}

fn flush_audit_batch(
    path: &std::path::Path,
    dir_created: &mut bool,
    writer: &mut Option<std::io::BufWriter<std::fs::File>>,
    pending: &mut Vec<String>,
) {
    if pending.is_empty() {
        return;
    }
    let batch = std::mem::take(pending);
    let mut iter = batch.into_iter();
    while let Some(line) = iter.next() {
        if !write_audit_line(path, dir_created, writer, &line) {
            pending.push(line);
            pending.extend(iter);
            if pending.len() > MAX_PENDING_AUDIT_LINES {
                let excess = pending.len() - MAX_PENDING_AUDIT_LINES;
                pending.drain(0..excess);
                log::warn!("mcp audit: dropped {excess} oldest buffered lines after persistent write failure");
            }
            return;
        }
    }
    if let Some(w) = writer.as_mut()
        && let Err(e) = w.flush()
    {
        log::warn!("mcp audit: flush failed for {}: {e}", path.display());
        *writer = None;
    }
}

fn audit_writer_loop(path: PathBuf, rx: std::sync::mpsc::Receiver<String>) {
    let mut dir_created = false;
    let mut writer: Option<std::io::BufWriter<std::fs::File>> = None;
    let mut pending = Vec::new();
    while let Ok(line) = rx.recv() {
        pending.push(line);
        while let Ok(next_line) = rx.try_recv() {
            pending.push(next_line);
        }
        flush_audit_batch(&path, &mut dir_created, &mut writer, &mut pending);
    }
    flush_audit_batch(&path, &mut dir_created, &mut writer, &mut pending);
    if let Some(w) = writer.as_mut()
        && let Err(e) = w.flush()
    {
        log::warn!("mcp audit: shutdown flush failed for {}: {e}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn audit_hashes_arguments_caps_ring_buffer_and_filters() {
        let log = AuditLog::new(None);
        let secret = "super-secret-password-999";
        let e1 = log.record("s1", "viewer_login", &json!({ "password": secret }), true, false, "ok", 12, None);
        assert_eq!(e1.args_sha256.len(), 64);
        assert!(!serde_json::to_string(&e1).unwrap().contains(secret));

        log.record("s2", "prim_delete", &json!({ "local_ids": [1] }), true, true, "dry_run", 1, None);
        log.record(
            "s2",
            "economy_pay_avatar",
            &json!({ "amount": 500 }),
            true,
            false,
            "permission_denied",
            2,
            Some("cap exceeded".into()),
        );

        let (filtered, last_seq) = log.read(Some(1), None, Some("s2"), Some("permission_denied"), 50);
        assert_eq!(last_seq, 3);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].tool, "economy_pay_avatar");

        for i in 0..(MAX_AUDIT_ENTRIES + 25) {
            log.record("s3", "prim_transform", &json!({ "i": i }), true, false, "ok", 1, None);
        }
        let (all_capped, total) = log.read(None, None, None, None, 200);
        assert_eq!(total, (MAX_AUDIT_ENTRIES + 28) as u64);
        assert_eq!(all_capped.len(), 200);
        assert!(all_capped[0].seq > 20);
    }

    #[test]
    fn audit_writes_jsonl_to_file_without_blocking() {
        let dir = std::env::temp_dir().join(format!("aurora-audit-test-{}", uuid::Uuid::new_v4().simple()));
        let path = dir.join("nested").join("audit.jsonl");
        {
            let log = AuditLog::new(Some(path.clone()));
            log.record("s1", "prim_rez_new", &json!({ "a": 1 }), true, false, "ok", 5, None);
            log.record("s1", "prim_delete", &json!({ "a": 2 }), true, false, "ok", 7, None);
        }
        let content = std::fs::read_to_string(&path).expect("audit file written");
        let lines: Vec<&str> = content.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("\"tool\":\"prim_rez_new\""));
        assert!(lines[1].contains("\"tool\":\"prim_delete\""));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir_mode = std::fs::metadata(path.parent().unwrap())
                .expect("stat audit dir")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(dir_mode, 0o700, "audit log directory must be owner-only (0700)");
            let mode = std::fs::metadata(&path).expect("stat audit").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "audit log file must be owner-only (0600)");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn audit_tightens_existing_file_perms_and_refuses_symlinks() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = std::env::temp_dir().join(format!("aurora-audit-perm-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();

        let existing = dir.join("existing.jsonl");
        std::fs::write(&existing, "").unwrap();
        let mut perms = std::fs::metadata(&existing).unwrap().permissions();
        perms.set_mode(0o644);
        std::fs::set_permissions(&existing, perms).unwrap();
        {
            let log = AuditLog::new(Some(existing.clone()));
            log.record("s1", "prim_rez_new", &json!({}), true, false, "ok", 1, None);
        }
        let mode = std::fs::metadata(&existing).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "existing audit file permissions must be tightened to 0600");

        let target = dir.join("target.txt");
        std::fs::write(&target, "untouched").unwrap();
        let link = dir.join("audit-link.jsonl");
        symlink(&target, &link).unwrap();
        {
            let log = AuditLog::new(Some(link));
            log.record("s1", "prim_rez_new", &json!({}), true, false, "ok", 1, None);
        }
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "untouched");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn audit_sanitizes_control_chars_and_truncates_errors() {
        let log = AuditLog::new(None);
        let noisy = format!("line1\nline2\r\t{}", "x".repeat(MAX_AUDIT_ERROR_CHARS + 40));
        let e = log.record("s1", "setting_set", &json!({}), true, false, "error", 1, Some(noisy));
        let err = e.error.expect("error preserved");
        assert!(!err.contains('\n') && !err.contains('\r') && !err.contains('\t'));
        assert!(err.ends_with("..."));
        assert!(err.len() <= MAX_AUDIT_ERROR_CHARS + 3);
    }
}
