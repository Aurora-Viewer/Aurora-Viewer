// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloaterabout.cpp, newview/llfloaterabout.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/llappviewer.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! What the computer is (LLFloaterAbout::getInfo's CPU, memory, concurrency
//! and OS lines, indra/newview/llfloaterabout.cpp, originally LGPL 2.1),
//! read with sysinfo. Shared by About (`app/about.rs`) and the Dev
//! Toolbox's J4. sysinfo takes a while to read the system: the frame asks
//! a `Reading`, filled by a thread, and never waits for it.

use std::sync::{Arc, OnceLock};

/// The machine and the viewer's share of its memory.
#[derive(Clone, Debug, PartialEq)]
pub struct Machine {
    /// "Windows 11 Pro 26200 (x86_64)".
    pub os: String,
    pub cpu: String,
    /// Logical processors (the Legacy Viewer's "Concurrency").
    pub threads: usize,
    pub memory_mb: u64,
    /// What the viewer's process holds in memory now (the Legacy Viewer's
    /// "Used"), when the system tells.
    pub viewer_mb: Option<u64>,
}

impl Machine {
    /// Read the system now. Blocking: off the frame.
    pub fn read() -> Machine {
        use sysinfo::{CpuRefreshKind, MemoryRefreshKind, ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System};
        let mut system = System::new_with_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::nothing())
                .with_memory(MemoryRefreshKind::nothing().with_ram()),
        );
        let viewer_mb = sysinfo::get_current_pid().ok().and_then(|pid| {
            system.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing().with_memory());
            system.process(pid).map(|p| p.memory() / MIB)
        });
        Machine {
            os: format!(
                "{} ({})",
                System::long_os_version().unwrap_or_else(|| std::env::consts::OS.into()),
                std::env::consts::ARCH
            ),
            cpu: brand(&system).unwrap_or("unknown").to_owned(),
            threads: threads(&system),
            memory_mb: system.total_memory() / MIB,
            viewer_mb,
        }
    }

    /// The memory line, as the Legacy Viewer's AboutSystem writes it
    /// (English, for support): "32768 MB (viewer: 1204 MB)".
    pub fn memory_text(&self) -> String {
        match self.viewer_mb {
            Some(used) => format!("{} MB (viewer: {used} MB)", self.memory_mb),
            None => format!("{} MB", self.memory_mb),
        }
    }
}

const MIB: u64 = 1024 * 1024;

/// The CPU's brand as the system names it, if it does.
fn brand(system: &sysinfo::System) -> Option<&str> {
    system.cpus().first().map(|c| c.brand().trim()).filter(|b| !b.is_empty())
}

/// The logical processors of the whole PC. On Windows sysinfo counts only
/// the current processor group (GetSystemInfo's dwNumberOfProcessors, 64 at
/// most), and a PC with more threads has several groups:
/// GetActiveProcessorCount counts them all.
fn threads(system: &sysinfo::System) -> usize {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{ALL_PROCESSOR_GROUPS, GetActiveProcessorCount};
        // SAFETY: a group number by value, no pointer, no state changed.
        let all = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) };
        if all > 0 {
            return all as usize;
        }
    }
    system.cpus().len()
}

/// The machine as a crash report names it, read once at the start, as
/// Firestorm's crash reports carry it (LLAppViewer::writeSystemInfo's
/// CPUInfo/CPUString and RAMInfo/Physical, indra/newview/llappviewer.cpp,
/// originally LGPL 2.1): a crash in the first seconds, before the first
/// note of memory, still says how much the PC has.
pub struct AtStart {
    /// `cpu_text`, empty when the system names no processor.
    pub cpu: String,
    /// The PC's physical memory, 0 when the system does not tell.
    pub ram_mb: u64,
}

/// Read `AtStart`: the list of processors without their usage or frequency
/// (on Windows the usage counters are the slow part of sysinfo), and the RAM
/// total.
pub fn at_start() -> AtStart {
    use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};
    let system = System::new_with_specifics(
        RefreshKind::nothing()
            .with_cpu(CpuRefreshKind::nothing())
            .with_memory(MemoryRefreshKind::nothing().with_ram()),
    );
    AtStart {
        cpu: cpu_text(brand(&system), threads(&system)),
        ram_mb: system.total_memory() / MIB,
    }
}

/// "Intel(R) Core(TM) i9-14900KF (32 threads)"; empty when the system
/// names no processor.
fn cpu_text(brand: Option<&str>, threads: usize) -> String {
    match (brand, threads) {
        (Some(brand), 0) => brand.to_owned(),
        (Some(brand), threads) => format!("{brand} ({threads} threads)"),
        (None, 0) => String::new(),
        (None, threads) => format!("unknown ({threads} threads)"),
    }
}

/// The system as the login names it (`aurora_net::login::Platform`): the
/// Windows build, the macOS product version or the Linux kernel release.
/// Read once, at the first login (one registry value, sysctl or uname).
pub fn login_platform() -> aurora_net::login::Platform {
    use aurora_net::login::Platform;
    use sysinfo::System;
    static PLATFORM: OnceLock<Platform> = OnceLock::new();
    PLATFORM
        .get_or_init(|| {
            if cfg!(windows) {
                Platform::windows(&System::kernel_version().unwrap_or_default(), cfg!(target_arch = "x86_64"))
            } else if cfg!(target_os = "macos") {
                Platform::macos(&System::os_version().unwrap_or_default())
            } else {
                Platform::linux(&System::kernel_version().unwrap_or_default())
            }
        })
        .clone()
}

/// A `Machine` a thread is reading; empty until it is read.
#[derive(Clone, Debug, Default)]
pub struct Reading(Arc<OnceLock<Machine>>);

impl Reading {
    /// Start reading the system in the background.
    pub fn start() -> Reading {
        let reading = Reading::default();
        let fill = reading.0.clone();
        let spawned = std::thread::Builder::new().name("system-info".into()).spawn(move || {
            let _ = fill.set(Machine::read());
        });
        if let Err(e) = spawned {
            log::warn!("system information not read: {e}");
        }
        reading
    }

    /// A reading already done, for tests and the demo.
    #[cfg(test)]
    pub fn done(machine: Machine) -> Reading {
        let reading = Reading::default();
        let _ = reading.0.set(machine);
        reading
    }

    pub fn get(&self) -> Option<&Machine> {
        self.0.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_line_names_the_viewer_share_only_when_known() {
        let mut m = Machine {
            os: "Windows 11 (x86_64)".into(),
            cpu: "CPU".into(),
            threads: 16,
            memory_mb: 32768,
            viewer_mb: Some(1204),
        };
        assert_eq!(m.memory_text(), "32768 MB (viewer: 1204 MB)");
        m.viewer_mb = None;
        assert_eq!(m.memory_text(), "32768 MB");
    }

    #[test]
    fn the_cpu_text_names_the_brand_and_its_threads() {
        assert_eq!(
            cpu_text(Some("AMD Ryzen 9 7950X3D 16-Core Processor"), 32),
            "AMD Ryzen 9 7950X3D 16-Core Processor (32 threads)"
        );
        assert_eq!(cpu_text(Some("Apple M3 Pro"), 0), "Apple M3 Pro");
        assert_eq!(cpu_text(None, 8), "unknown (8 threads)");
        assert_eq!(cpu_text(None, 0), "");
    }

    #[test]
    fn a_reading_is_empty_until_filled() {
        assert!(Reading::default().get().is_none());
        let m = Machine {
            os: String::new(),
            cpu: String::new(),
            threads: 1,
            memory_mb: 1,
            viewer_mb: None,
        };
        assert_eq!(Reading::done(m.clone()).get(), Some(&m));
    }
}
