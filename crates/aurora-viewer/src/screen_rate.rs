// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] llwindow/llwindowwin32.cpp, llwindow/llwindowwin32.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/llstatusbar.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, FIRE-14482, frame rate in
//     the status bar) and Beq Janus (its colors)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Refresh rate of the screen the window is on, kept current.
//!
//! The frame limiter needs it outside the world (the login screen never runs
//! above the screen rate) and to know when the vertical synchronization
//! already paces the frames. The window moves between screens of different
//! rates and a screen changes its mode while the viewer runs; winit reports
//! neither, so the screen under the window is asked again from time to time:
//! on Windows `MonitorFromWindow` and `EnumDisplaySettingsExW` for the
//! current mode, a few microseconds.
//!
//! Not while the window is minimized: it is on no screen and draws nothing
//! to pace, and `EnumDisplaySettingsExW` asks the display driver, which can
//! hold it as long as the GPU holds a present (a freeze report, #3064: the
//! main thread waited there 10 s while the render thread sat in the
//! driver's present, minimized, after hours with a VR runtime on the card).
//! The rate of the last screen is kept and looked at again on restore.
//!
//! The name in the log is not winit's `MonitorHandle::name` on Windows:
//! that unwraps `GetMonitorInfoW` and panics when the handle is stale
//! (`platform_impl/windows/monitor.rs:155`, #5507). A missing name is
//! "unknown". When `GetMonitorInfoW` fails, winit's
//! `refresh_rate_millihertz` returns `None`, so `hz` falls back to
//! `FALLBACK_HZ` (60 Hz) until a later read succeeds, the same as on `main`.
//!
//! Firestorm reads the rate once, of the primary display, when its window is
//! created (`LLWindowWin32`, indra/llwindow/llwindowwin32.cpp: `mRefreshRate`
//! from `EnumDisplaySettings(NULL, ENUM_CURRENT_SETTINGS)`) and only bounds
//! its automatic frame rate target with it. Each viewer process follows its
//! own window, so two viewers on two screens each keep their own rate.

use std::time::{Duration, Instant};
use winit::monitor::MonitorHandle;
use winit::window::Window;

/// Time between two looks at the screen under the window.
const PERIOD: Duration = Duration::from_secs(1);
/// Rate assumed while the system gives none.
const FALLBACK_HZ: f32 = 60.0;
/// Below this the value is not a rate: Windows reports 0 or 1 for "the
/// default rate of the display hardware" (virtual and remote displays).
const MIN_HZ: f32 = 10.0;

/// Rate in Hz from what the system reports in millihertz, None when it
/// gives no real rate (`FALLBACK_HZ` is assumed then).
fn reported_hz(millihertz: Option<u32>) -> Option<f32> {
    millihertz.map(|mhz| mhz as f32 / 1000.0).filter(|hz| *hz >= MIN_HZ)
}

/// Log label of a monitor name. A missing name (the handle went stale, or
/// the window is on no screen) is `unknown`.
fn screen_log_name(name: Option<String>) -> String {
    name.unwrap_or_else(|| "unknown".into())
}

/// The screen is looked at again once `PERIOD` has passed since `checked`,
/// never while the window is minimized (`None`: the system does not say).
fn due(checked: Option<Instant>, now: Instant, minimized: Option<bool>) -> bool {
    minimized != Some(true) && checked.is_none_or(|t| now.saturating_duration_since(t) >= PERIOD)
}

pub struct ScreenRate {
    hz: f32,
    /// Whether `hz` is what the system reported, not `FALLBACK_HZ`.
    known: bool,
    monitor: Option<MonitorHandle>,
    checked: Option<Instant>,
}

impl Default for ScreenRate {
    fn default() -> Self {
        Self {
            hz: FALLBACK_HZ,
            known: false,
            monitor: None,
            checked: None,
        }
    }
}

impl ScreenRate {
    /// Current rate of the screen under the window (Hz).
    pub fn hz(&self) -> f32 {
        self.hz
    }

    /// The rate the system reported, None while it gives none: the status
    /// bar's frame rate colour takes no vsync target from a guessed rate,
    /// as Firestorm skips it when `getRefreshRate` is not above 0
    /// (LLStatusBar::refresh, indra/newview/llstatusbar.cpp, FIRE-14482).
    pub fn reported_hz(&self) -> Option<f32> {
        self.known.then_some(self.hz)
    }

    /// Follow the window: at most once per `PERIOD`, the screen it is on and
    /// the rate of that screen's current mode, not while it is minimized.
    /// Changes go to the log.
    pub fn poll(&mut self, window: &Window, now: Instant) {
        if !due(self.checked, now, window.is_minimized()) {
            return;
        }
        self.checked = Some(now);
        let monitor = window.current_monitor();
        let reported = reported_hz(monitor.as_ref().and_then(|m| m.refresh_rate_millihertz()));
        self.known = reported.is_some();
        let hz = reported.unwrap_or(FALLBACK_HZ);
        if monitor != self.monitor || hz != self.hz {
            let name = screen_log_name(monitor.as_ref().and_then(crate::window_display::monitor_name));
            log::info!("screen under the window: {name}, {hz:.0} Hz");
            self.monitor = monitor;
            self.hz = hz;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_from_the_system_value() {
        assert_eq!(reported_hz(Some(144_000)), Some(144.0));
        assert_eq!(reported_hz(Some(59_940)), Some(59.94));
        assert_eq!(reported_hz(Some(600_000)), Some(600.0));
        assert_eq!(reported_hz(Some(10_000)), Some(10.0));
        // no answer, or "hardware default" (0 or 1 Hz): no rate, never a
        // 1 fps cap; the limiter assumes 60 Hz, the status bar no target
        assert_eq!(reported_hz(None), None);
        assert_eq!(reported_hz(Some(0)), None);
        assert_eq!(reported_hz(Some(1_000)), None);
        let unknown = ScreenRate::default();
        assert_eq!(unknown.hz(), 60.0);
        assert_eq!(unknown.reported_hz(), None);
    }

    #[test]
    fn screen_is_looked_at_once_per_period() {
        let t0 = Instant::now();
        assert!(due(None, t0, Some(false)));
        assert!(!due(Some(t0), t0, Some(false)));
        assert!(!due(Some(t0), t0 + Duration::from_millis(999), Some(false)));
        assert!(due(Some(t0), t0 + PERIOD, Some(false)));
        // a clock read before the last check never panics nor triggers
        assert!(!due(Some(t0 + PERIOD), t0, Some(false)));
    }

    #[test]
    fn a_minimized_window_asks_the_screen_nothing() {
        let t0 = Instant::now();
        let later = t0 + PERIOD * 60;
        assert!(!due(None, t0, Some(true)));
        assert!(!due(Some(t0), later, Some(true)));
        // restored: asked at once, the period long past
        assert!(due(Some(t0), later, Some(false)));
        // systems that cannot tell (Wayland): as before
        assert!(due(Some(t0), later, None));
        assert!(!due(Some(t0), t0, None));
    }

    #[test]
    fn a_missing_monitor_name_is_logged_as_unknown() {
        assert_eq!(screen_log_name(None), "unknown");
        assert_eq!(screen_log_name(Some(r"\\.\DISPLAY1".into())), r"\\.\DISPLAY1");
    }

    /// `GetMonitorInfoW` failed. winit 0.30.13 unwraps that inside
    /// `MonitorHandle::name` (monitor.rs:155); the log must still be written.
    #[test]
    fn a_stale_monitor_name_is_logged_as_unknown_without_panicking() {
        let name = screen_log_name(crate::window_display::name_from_monitor_info(None));
        assert_eq!(name, "unknown");
    }
}
