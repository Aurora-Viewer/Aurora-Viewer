//! Display identity and recovery for native window placement.
//!
//! This is geometry support for the existing viewer and detached-window
//! paths, not a second window manager. Coordinates are physical pixels;
//! saved window sizes are logical points.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use winit::dpi::PhysicalPosition;
use winit::monitor::MonitorHandle;
use winit::window::Window;

const SCALE_FACTOR_DENOMINATOR: u32 = 1000;
const DECORATION_WIDTH: u32 = 16;
const DECORATION_HEIGHT: u32 = 40;
const TITLE_WIDTH: i64 = 96;
const TITLE_HEIGHT: i64 = 40;
const REACHABLE_WIDTH: i64 = 40;
const REACHABLE_HEIGHT: i64 = 10;
/// The least a system's title bar adds above a window's content, in logical
/// points. Less than `DECORATION_HEIGHT`: a window dragged from the top to the
/// bottom of the screen has to fit it.
const TITLE_BAR_LEAST: f64 = 28.0;

/// The monitor's name, or `None` when the system has none.
///
/// On Windows this is `GetMonitorInfoW` on the handle. winit 0.30.13's
/// `MonitorHandle::name` unwraps that call
/// (`platform_impl/windows/monitor.rs:155`) and panics when the handle is
/// stale: the monitor slept, was unplugged, or the mode changed (a display
/// change, a remote session, an HDR toggle). The method's contract is
/// `None` then (#5507). `hmonitor` only returns the handle.
/// Linux and macOS call winit's `name`. That path does not unwrap
/// `GetMonitorInfoW`; only the Windows implementation does.
pub(crate) fn monitor_name(monitor: &MonitorHandle) -> Option<String> {
    #[cfg(windows)]
    {
        use winit::platform::windows::MonitorHandleExtWindows;
        name_from_hmonitor(monitor.hmonitor())
    }
    #[cfg(not(windows))]
    {
        monitor.name()
    }
}

/// Device name from a `GetMonitorInfoW` result. `None` is a failed call
/// (a null or stale `HMONITOR`): winit unwraps that and panics.
#[cfg(any(windows, test))]
pub(crate) fn name_from_monitor_info(info: Option<&[u16]>) -> Option<String> {
    let chars = info?;
    let end = chars.iter().position(|&unit| unit == 0).unwrap_or(chars.len());
    Some(String::from_utf16_lossy(&chars[..end]))
}

/// The device name `GetMonitorInfoW` gives for a handle, read through
/// screen_info.rs, which does not unwrap a stale one.
#[cfg(windows)]
fn name_from_hmonitor(handle: isize) -> Option<String> {
    let info = crate::screen_info::monitor_info(handle);
    name_from_monitor_info(info.as_ref().map(|info| &info.szDevice[..]))
}

/// The display identity and geometry at the time window placement was saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SavedDisplay {
    pub name: Option<String>,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// Scale factor in thousandths, avoiding non-finite persisted floats.
    pub scale_milli: u32,
}

impl Default for SavedDisplay {
    fn default() -> Self {
        Self {
            name: None,
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            scale_milli: SCALE_FACTOR_DENOMINATOR,
        }
    }
}

impl SavedDisplay {
    /// None for a screen the system no longer describes: winit 0.30 panics
    /// reading its name or size on Windows, so the name goes through
    /// `monitor_name` and the size through screen_info.rs (#4851), and such
    /// a screen is no place for a window.
    pub(crate) fn from_monitor(monitor: &MonitorHandle) -> Option<Self> {
        let size = crate::screen_info::size(monitor)?;
        let position = monitor.position();
        Some(Self {
            name: monitor_name(monitor)
                .filter(|name| !name.trim().is_empty())
                .map(|name| name.chars().take(256).collect()),
            x: position.x,
            y: position.y,
            width: size.width,
            height: size.height,
            scale_milli: scale_milli(monitor.scale_factor()),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Display {
    pub name: Option<String>,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale_milli: u32,
}

impl Display {
    pub(crate) fn saved(&self) -> SavedDisplay {
        SavedDisplay {
            name: self.name.clone(),
            x: self.x,
            y: self.y,
            width: self.width,
            height: self.height,
            scale_milli: self.scale_milli,
        }
    }
}

impl Display {
    /// None for a screen the system no longer describes
    /// ([`SavedDisplay::from_monitor`]).
    pub(crate) fn from_monitor(monitor: &MonitorHandle) -> Option<Self> {
        SavedDisplay::from_monitor(monitor).map(Self::from)
    }
}

/// The screens the system still describes, with their displays: the same
/// index in both, so a placement's `monitor_index` names its screen.
pub(crate) fn described(monitors: impl Iterator<Item = MonitorHandle>) -> (Vec<MonitorHandle>, Vec<Display>) {
    monitors
        .filter_map(|monitor| {
            let display = Display::from_monitor(&monitor)?;
            Some((monitor, display))
        })
        .unzip()
}

impl From<SavedDisplay> for Display {
    fn from(saved: SavedDisplay) -> Self {
        Self {
            name: saved.name,
            x: saved.x,
            y: saved.y,
            width: saved.width,
            height: saved.height,
            scale_milli: saved.scale_milli,
        }
    }
}

impl From<&SavedDisplay> for Display {
    fn from(saved: &SavedDisplay) -> Self {
        saved.clone().into()
    }
}

/// Persisted placement of one detached interface window.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SavedWindowPlacement {
    pub position: Option<(i32, i32)>,
    pub display: Option<SavedDisplay>,
}

/// Indexed by the same stable numeric egui IDs as the saved layout.
pub(crate) type OutsidePlacements = HashMap<u64, SavedWindowPlacement>;

pub(crate) fn read_outside_placements<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<OutsidePlacements, D::Error> {
    // Preview builds of the feature stored the raw floater IDs as strings.
    let entries = HashMap::<String, SavedWindowPlacement>::deserialize(deserializer)?;
    Ok(entries
        .into_iter()
        .map(|(key, placement)| (key.parse().unwrap_or_else(|_| egui::Id::unique(key.as_str()).value()), placement))
        .collect())
}

impl SavedWindowPlacement {
    pub(crate) fn from_window(window: &Window) -> Option<Self> {
        let position = normal_position(window)?;
        Some(Self {
            position: Some(position),
            display: window.current_monitor().as_ref().and_then(SavedDisplay::from_monitor),
        })
    }
}

pub(crate) fn normal_position(window: &Window) -> Option<(i32, i32)> {
    if window.fullscreen().is_some() || window.is_maximized() || window.is_minimized().unwrap_or(false) {
        return None;
    }
    window.outer_position().ok().map(|p| (p.x, p.y))
}

pub(crate) fn remember(placements: &mut OutsidePlacements, key: u64, window: &Window) {
    if let Some(mut placement) = SavedWindowPlacement::from_window(window) {
        if placement.display.is_none() {
            placement.display = placements.get(&key).and_then(|old| old.display.clone());
        }
        placements.insert(key, placement);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Placement {
    pub monitor_index: usize,
    pub position: PhysicalPosition<i32>,
}

/// Finds the current monitor corresponding to a winit handle.
pub(crate) fn monitor_index(monitor: Option<&MonitorHandle>, displays: &[Display]) -> Option<usize> {
    let saved = monitor.and_then(SavedDisplay::from_monitor)?;
    matching_display(&saved, displays)
}

pub(crate) fn reachable_placement(displays: &[Display], position: (i32, i32)) -> Option<Placement> {
    let (x, y) = position;
    let monitor_index = displays.iter().position(|d| titlebar_reachable(d, x, y))?;
    Some(Placement {
        monitor_index,
        position: PhysicalPosition::new(x, y),
    })
}

/// Restores a physical position on the saved display when it still exists,
/// scaling its offset when that display's DPI or origin changed. Otherwise it
/// keeps a reachable position or centers on `home`. `asked` is the position
/// requested by the current viewer/window layout. No monitor data means the
/// caller should leave placement to the operating system.
pub(crate) fn restore_placement(
    saved_display: Option<&SavedDisplay>,
    saved_position: Option<(i32, i32)>,
    asked: Option<(i32, i32)>,
    logical_size: (u32, u32),
    displays: &[Display],
    home: usize,
) -> Option<Placement> {
    if displays.is_empty() {
        return None;
    }
    let home = if home < displays.len() { home } else { 0 };
    let matched = saved_position.and_then(|_| saved_display.and_then(|saved| matching_display(saved, displays)));
    let saved_reachable = saved_position.and_then(|(x, y)| displays.iter().position(|d| titlebar_reachable(d, x, y)));
    let asked_reachable = asked.and_then(|(x, y)| displays.iter().position(|d| titlebar_reachable(d, x, y)));
    let monitor_index = matched.or(saved_reachable).or(asked_reachable).unwrap_or(home);
    let display = &displays[monitor_index];

    if let (Some(saved), Some((x, y)), Some(index)) = (saved_display, saved_position, matched) {
        let target = &displays[index];
        if same_geometry(saved, target)
            && let Some(reachable) = saved_reachable
        {
            return Some(Placement {
                monitor_index: reachable,
                position: PhysicalPosition::new(x, y),
            });
        }
        let scale = i64::from(target.scale_milli);
        let denominator = i64::from(saved.scale_milli.max(1));
        let translated = (
            i64::from(target.x) + (i64::from(x) - i64::from(saved.x)) * scale / denominator,
            i64::from(target.y) + (i64::from(y) - i64::from(saved.y)) * scale / denominator,
        );
        let (x, y) = clamp_to_display(target, translated.0, translated.1, logical_size);
        return Some(Placement {
            monitor_index: index,
            position: PhysicalPosition::new(x, y),
        });
    }

    if let Some((x, y)) = saved_position
        && titlebar_reachable(display, x, y)
    {
        return Some(Placement {
            monitor_index,
            position: PhysicalPosition::new(x, y),
        });
    }
    if let Some((x, y)) = asked
        && asked_reachable == Some(monitor_index)
        && titlebar_reachable(display, x, y)
    {
        return Some(Placement {
            monitor_index,
            position: PhysicalPosition::new(x, y),
        });
    }

    let (x, y) = center_on_display(display, logical_size);
    Some(Placement {
        monitor_index,
        position: PhysicalPosition::new(x, y),
    })
}

/// The size to open at instead of `saved` (both logical), when the saved one
/// covers the screen without fitting it, as a size from a larger screen does:
/// 80 % of the screen. A size that fits, title bar included, is the user's own
/// and is kept, however close to the whole screen (#7265). One that passes the screen in one
/// direction only is kept while the other stays short of the whole screen: a
/// window stretched over two screens, under 90 % of their height.
pub(crate) fn size_for_smaller_screen(saved: (u32, u32), screen: (u32, u32), scale: f64) -> Option<(u32, u32)> {
    let (width, height) = (f64::from(saved.0), f64::from(saved.1));
    let (screen_width, screen_height) = (f64::from(screen.0) / scale, f64::from(screen.1) / scale);
    let covers = width >= screen_width * 0.95 && height >= screen_height * 0.9;
    let fits = width <= screen_width && height + TITLE_BAR_LEAST <= screen_height;
    (covers && !fits).then_some(((screen_width * 0.8) as u32, (screen_height * 0.8) as u32))
}

/// A useful part of the title bar must remain visible to recover a window.
pub(crate) fn titlebar_reachable(display: &Display, x: i32, y: i32) -> bool {
    let left = i64::from(display.x);
    let top = i64::from(display.y);
    let right = left + i64::from(display.width);
    let bottom = top + i64::from(display.height);
    let x = i64::from(x);
    let y = i64::from(y);
    let visible_width = (x + TITLE_WIDTH).min(right) - x.max(left);
    let visible_height = (y + TITLE_HEIGHT).min(bottom) - y.max(top);
    visible_width >= REACHABLE_WIDTH && visible_height >= REACHABLE_HEIGHT
}

/// Keep a restored window whole on its display when it fits; on smaller
/// displays, keep its upper-left title area reachable.
pub(crate) fn clamp_to_display(display: &Display, x: i64, y: i64, logical_size: (u32, u32)) -> (i32, i32) {
    let (window_width, window_height) = decorated_size(logical_size, display.scale_milli);
    let left = i64::from(display.x);
    let top = i64::from(display.y);
    let right = left + i64::from(display.width);
    let bottom = top + i64::from(display.height);
    let max_x = (right - i64::from(window_width)).max(left);
    let max_y = (bottom - i64::from(window_height)).max(top);
    (
        x.clamp(left, max_x).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
        y.clamp(top, max_y).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
    )
}

fn center_on_display(display: &Display, logical_size: (u32, u32)) -> (i32, i32) {
    let (width, height) = decorated_size(logical_size, display.scale_milli);
    let x = i64::from(display.x) + (i64::from(display.width) - i64::from(width).min(i64::from(display.width))).max(0) / 2;
    let y = i64::from(display.y) + (i64::from(display.height) - i64::from(height).min(i64::from(display.height))).max(0) / 2;
    clamp_to_display(display, x, y, logical_size)
}

fn decorated_size(logical_size: (u32, u32), scale_milli: u32) -> (u32, u32) {
    let scale = u64::from(scale_milli.max(1));
    let width = (u64::from(logical_size.0) + u64::from(DECORATION_WIDTH)) * scale / u64::from(SCALE_FACTOR_DENOMINATOR);
    let height = (u64::from(logical_size.1) + u64::from(DECORATION_HEIGHT)) * scale / u64::from(SCALE_FACTOR_DENOMINATOR);
    (width.min(u64::from(u32::MAX)) as u32, height.min(u64::from(u32::MAX)) as u32)
}

fn matching_display(saved: &SavedDisplay, displays: &[Display]) -> Option<usize> {
    let named: Vec<_> = displays
        .iter()
        .enumerate()
        .filter(|(_, display)| saved.name.as_ref().is_some_and(|name| display.name.as_ref() == Some(name)))
        .collect();
    if !named.is_empty() {
        return named
            .into_iter()
            .min_by_key(|(_, display)| display_distance(saved, display))
            .map(|(index, _)| index);
    }
    displays
        .iter()
        .enumerate()
        .filter(|(_, display)| {
            (saved.name.is_none() || display.name.is_none())
                && saved.width == display.width
                && saved.height == display.height
                && saved.scale_milli.abs_diff(display.scale_milli) <= 50
        })
        .min_by_key(|(_, display)| display_distance(saved, display))
        .map(|(index, _)| index)
}

fn display_distance(saved: &SavedDisplay, display: &Display) -> u64 {
    let position = (i64::from(saved.x) - i64::from(display.x)).unsigned_abs() + (i64::from(saved.y) - i64::from(display.y)).unsigned_abs();
    let dimensions = (u64::from(saved.width.abs_diff(display.width)) + u64::from(saved.height.abs_diff(display.height))) * 4;
    let scale = u64::from(saved.scale_milli.abs_diff(display.scale_milli)) * 100;
    position + dimensions + scale
}

fn same_geometry(saved: &SavedDisplay, display: &Display) -> bool {
    saved.x == display.x
        && saved.y == display.y
        && saved.width == display.width
        && saved.height == display.height
        && saved.scale_milli == display.scale_milli
}

fn scale_milli(scale: f64) -> u32 {
    if scale.is_finite() && scale > 0.0 {
        (scale * f64::from(SCALE_FACTOR_DENOMINATOR)).round().clamp(250.0, 10_000.0) as u32
    } else {
        SCALE_FACTOR_DENOMINATOR
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(name: &str, x: i32, y: i32, width: u32, height: u32, scale_milli: u32) -> Display {
        Display {
            name: Some(name.into()),
            x,
            y,
            width,
            height,
            scale_milli,
        }
    }

    #[test]
    fn a_reachable_single_monitor_position_is_unchanged() {
        let screen = display("Primary", 0, 0, 1920, 1080, 1000);
        let saved = SavedDisplay {
            name: Some("Primary".into()),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            scale_milli: 1000,
        };
        let placement = restore_placement(Some(&saved), Some((120, 90)), None, (800, 600), &[screen], 0).unwrap();
        assert_eq!(placement.position, PhysicalPosition::new(120, 90));
    }

    #[test]
    fn follows_the_named_display_when_order_origin_and_scale_change() {
        let saved = SavedDisplay {
            name: Some("Panel A".into()),
            x: -1920,
            y: 0,
            width: 1920,
            height: 1080,
            scale_milli: 1000,
        };
        let displays = [
            display("Panel B", 0, 0, 2560, 1440, 1500),
            display("Panel A", 2560, -200, 1920, 1080, 1250),
        ];
        let placement = restore_placement(Some(&saved), Some((-1820, 80)), None, (1200, 800), &displays, 0).unwrap();
        assert_eq!(placement.monitor_index, 1);
        assert_eq!(placement.position, PhysicalPosition::new(2685, -170));
    }

    #[test]
    fn a_disconnected_display_falls_back_to_the_home_display_center() {
        let saved = SavedDisplay {
            name: Some("Disconnected".into()),
            x: -1920,
            y: 0,
            width: 1920,
            height: 1080,
            scale_milli: 1000,
        };
        let displays = [
            display("Primary", 0, 0, 1600, 900, 1000),
            display("Side", 1600, 0, 1280, 1024, 1000),
        ];
        let placement = restore_placement(Some(&saved), Some((-1800, 100)), None, (1200, 700), &displays, 1).unwrap();
        assert_eq!(placement.monitor_index, 1);
        assert_eq!(placement.position, PhysicalPosition::new(1632, 142));
    }

    #[test]
    fn a_different_named_display_of_the_same_size_does_not_take_over() {
        let saved = display("Unplugged", -1920, 0, 1920, 1080, 1000).saved();
        let screens = [
            display("Other", -1920, 1080, 1920, 1080, 1000),
            display("Home", 0, 0, 1600, 900, 1000),
        ];
        let placement = restore_placement(Some(&saved), Some((-1800, 100)), None, (800, 600), &screens, 1).unwrap();
        assert_eq!(placement.monitor_index, 1);
    }

    #[test]
    fn an_extreme_saved_position_is_unreachable_with_recovery_disabled() {
        let screens = [display("Home", 0, 0, 1600, 900, 1000)];
        assert_eq!(reachable_placement(&screens, (i32::MAX, i32::MAX)), None);
    }

    #[test]
    fn a_legacy_position_still_visible_on_any_display_is_preserved() {
        let displays = [
            display("Primary", 0, 0, 1600, 900, 1000),
            display("Side", -1280, 0, 1280, 1024, 1000),
        ];
        let placement = restore_placement(None, Some((-1200, 100)), None, (800, 600), &displays, 0).unwrap();
        assert_eq!(placement.monitor_index, 1);
        assert_eq!(placement.position, PhysicalPosition::new(-1200, 100));
    }

    #[test]
    fn an_offscreen_asked_position_uses_the_home_display() {
        let displays = [display("Primary", 0, 0, 1600, 900, 1000)];
        let placement = restore_placement(None, None, Some((-32000, -32000)), (800, 600), &displays, 0).unwrap();
        assert_eq!(placement.position, PhysicalPosition::new(392, 130));
    }

    #[test]
    fn a_small_display_keeps_the_title_area_reachable_for_a_large_window() {
        let screen = display("Small", -320, -200, 640, 480, 1000);
        let (x, y) = clamp_to_display(&screen, -900, -800, (1200, 700));
        assert_eq!((x, y), (-320, -200));
        assert!(titlebar_reachable(&screen, x, y));
    }

    #[test]
    fn a_nearly_full_size_that_fits_the_screen_is_kept() {
        // (#7265: these opened at 80 % of the screen)
        assert_eq!(size_for_smaller_screen((3732, 2054), (3840, 2160), 1.0), None);
        assert_eq!(size_for_smaller_screen((1900, 1000), (1920, 1080), 1.0), None);
        // from edge to edge, by hand
        assert_eq!(size_for_smaller_screen((1920, 1049), (1920, 1080), 1.0), None);
        // scaled screens: the saved size is logical, the screen's is not
        assert_eq!(size_for_smaller_screen((2500, 1380), (3840, 2160), 1.5), None);
        assert_eq!(size_for_smaller_screen((2194, 1190), (3840, 2160), 1.75), None);
    }

    #[test]
    fn a_size_from_a_larger_screen_opens_at_80_percent() {
        assert_eq!(size_for_smaller_screen((3732, 2054), (1920, 1080), 1.0), Some((1536, 864)));
        assert_eq!(size_for_smaller_screen((1900, 1000), (1920, 1080), 1.25), Some((1228, 691)));
        // too high alone, and nearly as wide
        assert_eq!(size_for_smaller_screen((1900, 1100), (1920, 1080), 1.0), Some((1536, 864)));
    }

    #[test]
    fn a_size_that_leaves_no_room_for_the_title_bar_opens_at_80_percent() {
        // the default size, on a screen of that size
        assert_eq!(size_for_smaller_screen((1600, 900), (1600, 900), 1.0), Some((1280, 720)));
        assert_eq!(size_for_smaller_screen((1600, 900), (3200, 1800), 2.0), Some((1280, 720)));
        assert_eq!(size_for_smaller_screen((1920, 1060), (1920, 1080), 1.0), Some((1536, 864)));
    }

    #[test]
    fn a_window_stretched_over_two_screens_is_kept_under_90_percent_of_their_height() {
        assert_eq!(size_for_smaller_screen((3800, 900), (1920, 1080), 1.0), None);
        assert_eq!(size_for_smaller_screen((1200, 2000), (1920, 1080), 1.0), None);
    }

    #[test]
    fn no_display_information_leaves_the_window_to_the_caller() {
        assert!(restore_placement(None, Some((-3000, 0)), None, (800, 600), &[], 0).is_none());
    }

    #[test]
    fn saved_outside_placement_round_trips_for_settings_persistence() {
        let saved = SavedWindowPlacement {
            position: Some((-1820, 80)),
            display: Some(SavedDisplay {
                name: Some("Panel A".into()),
                x: -1920,
                y: 0,
                width: 1920,
                height: 1080,
                scale_milli: 1250,
            }),
        };
        let encoded = serde_json::to_string(&saved).unwrap();
        let decoded: SavedWindowPlacement = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, saved);
    }

    #[test]
    fn settings_accept_preview_placement_keys_and_rewrite_them_as_numeric_ids() {
        let old = r#"{"outside_window_placements":{"conversations":{"position":[10,20]}}}"#;
        let settings: crate::settings::Settings = serde_json::from_str(old).unwrap();
        let key = egui::Id::unique("conversations").value();
        assert_eq!(settings.outside_window_placements[&key].position, Some((10, 20)));
        let written = serde_json::to_string(&settings).unwrap();
        let reread: crate::settings::Settings = serde_json::from_str(&written).unwrap();
        assert_eq!(reread.outside_window_placements, settings.outside_window_placements);
    }

    #[test]
    fn a_failed_monitor_query_has_no_name() {
        assert_eq!(name_from_monitor_info(None), None);
    }

    #[cfg(windows)]
    #[test]
    fn a_null_hmonitor_has_no_name() {
        assert_eq!(name_from_hmonitor(0), None);
    }

    #[test]
    fn a_device_name_stops_at_the_nul() {
        let mut chars = [0u16; 32];
        for (i, unit) in r"\\.\DISPLAY1".encode_utf16().enumerate() {
            chars[i] = unit;
        }
        assert_eq!(name_from_monitor_info(Some(&chars)).as_deref(), Some(r"\\.\DISPLAY1"));
        assert_eq!(name_from_monitor_info(Some(&[0u16; 4])).as_deref(), Some(""));
    }
}
