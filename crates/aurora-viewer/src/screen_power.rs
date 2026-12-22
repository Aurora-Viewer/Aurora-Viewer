//! Whether a screen is lit, as the kernel's mode setting (DRM) tells it of
//! the screen's connector. Read on Wayland by the window's state
//! (window_hidden.rs) once the compositor stops drawing the main window:
//! a screen asleep or switched off keeps the sound, a window not drawn on a
//! lit screen is hidden while the viewer does not have the focus. The pause
//! of the drawing while the screen is off reads it too (screen_off.rs).
//!
//! No Wayland protocol open to ordinary clients reports an output's power
//! state. wlroots' output power management (`zwlr_output_power_v1`)
//! allows one object per output across all clients and is meant for
//! desktop shells: a viewer holding one would make a power tool fail on
//! that output. KWin's DPMS protocol (`org_kde_kwin_dpms`) tells regular
//! clients not to use it, Mutter has a D-Bus property only, and niri offers
//! none. The kernel keeps the state of every connector in sysfs, whatever
//! the compositor: `/sys/class/drm/card<N>-<connector>/` holds `status`
//! (`connected`, `disconnected`, or `unknown` for a connector it cannot
//! probe), `enabled` (whether an encoder drives it) and `dpms` (`On` or
//! `Off`, as the last commit set it). In mainline Linux the three print
//! fields the kernel keeps on the connector (`READ_ONCE`, drm_sysfs.c
//! `status_show`, `enabled_show`, `dpms_show`), with no lock taken and no
//! probe of the screen: a read costs a small file read.
//!
//! The connector is found by the name of the window's Wayland output, the
//! kernel's on most compositors, though the protocol does not promise that
//! (wayland.xml, `wl_output.name`: no convention for its contents), so a
//! name that matches no connector reads unknown; Mutter names an `HDMI-A`
//! connector `HDMI-<n>`, which is matched to `HDMI-A-<n>`. The kernel
//! numbers the connectors of each type across all the cards of the system
//! (one counter per type, drm_connector.c, `connector_type_id`), so a name
//! finds one connector whichever card has it: with two cards, one can hold
//! `DP-4`, `DP-5` and `HDMI-A-2`, the other `DP-1` to `DP-3` and
//! `HDMI-A-1`. `disconnected` (a screen switched off at its button that
//! drops its link reads so) or `dpms` not `On`: off. `dpms` `On` and
//! enabled: lit, the status `connected` or `unknown`. Anything else is
//! unknown: a status the kernel does not print today, a driver that does
//! not keep `enabled` current (it reads `disabled` with the screen lit), a
//! sandbox without `/sys`, a nested or remote session whose output is no
//! connector, a read that fails. An unknown screen leaves the decision to
//! the focus (window_hidden.rs): this module can be dropped, its one call
//! returning `None`, with no other change. `AURORA_SCREEN_STATE=0` does
//! that for one launch.

use std::path::Path;

/// The screen named `output` (a Wayland output's name): lit, off, or
/// `None` when unknown, and with `AURORA_SCREEN_STATE=0`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn lit(output: &str) -> Option<bool> {
    static NOT_READ: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let not_read = *NOT_READ.get_or_init(|| {
        let not_read = std::env::var("AURORA_SCREEN_STATE").is_ok_and(|v| v.trim() == "0");
        if not_read {
            log::info!("screen state: not read (AURORA_SCREEN_STATE=0), the focus alone tells a hidden window from a screen asleep");
        }
        not_read
    });
    if not_read {
        return None;
    }
    screen_lit(Path::new("/sys"), output)
}

/// Whether every screen is off, as far as the kernel tells: one lit or
/// unknown is enough for no, and so is none found, or
/// `AURORA_SCREEN_STATE=0` (`lit` is asked first and says so).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn all_off() -> bool {
    every_screen_off(Path::new("/sys"))
}

/// `all_off` under `root` (`/sys`). A writeback connector is no screen.
pub fn every_screen_off(root: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(root.join("class/drm")) else {
        return false;
    };
    let mut found = false;
    for entry in entries {
        let Ok(entry) = entry else {
            return false;
        };
        if entry
            .file_name()
            .to_str()
            .and_then(connector_name)
            .is_none_or(|name| name.starts_with("Writeback-"))
        {
            continue;
        }
        if connector_lit(&entry.path()) != Some(false) {
            return false;
        }
        found = true;
    }
    found
}

/// The connector state of the screen named `output`, under `root` (`/sys`).
pub fn screen_lit(root: &Path, output: &str) -> Option<bool> {
    // (Mutter's name for the kernel's HDMI-A-<n>)
    let hdmi = output
        .strip_prefix("HDMI-")
        .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .map(|n| format!("HDMI-A-{n}"));
    let connector = std::fs::read_dir(root.join("class/drm"))
        .ok()?
        .flatten()
        .find(|entry| {
            entry
                .file_name()
                .to_str()
                .and_then(connector_name)
                .is_some_and(|name| name == output || hdmi.as_deref() == Some(name))
        })?
        .path();
    connector_lit(&connector)
}

/// The state of the connector whose folder is `connector`.
fn connector_lit(connector: &Path) -> Option<bool> {
    let read = |file: &str| std::fs::read_to_string(connector.join(file)).ok();
    // (the three the kernel prints, drm_get_connector_status_name;
    // `unknown`, a connector it cannot probe, goes on as `connected` does)
    match read("status")?.trim() {
        "disconnected" => return Some(false),
        "connected" | "unknown" => {}
        _ => return None,
    }
    if read("dpms")?.trim() != "On" {
        return Some(false);
    }
    (read("enabled")?.trim() == "enabled").then_some(true)
}

/// The connector of an entry of `/sys/class/drm`: `DP-3` of `card1-DP-3`;
/// `None` for a card itself (`card1`), a render node and the rest.
fn connector_name(entry: &str) -> Option<&str> {
    let (card, connector) = entry.strip_prefix("card")?.split_once('-')?;
    (!card.is_empty() && card.bytes().all(|b| b.is_ascii_digit()) && !connector.is_empty()).then_some(connector)
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::path::PathBuf;

    /// A `/sys` of its own in the temporary folder, removed at the end.
    struct Sys(PathBuf);

    impl Sys {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("aurora-screen-power-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(root.join("class/drm")).expect("the test's /sys");
            // (what sits beside the connectors)
            std::fs::create_dir_all(root.join("class/drm/card1")).expect("a card");
            std::fs::create_dir_all(root.join("class/drm/renderD128")).expect("a render node");
            std::fs::write(root.join("class/drm/version"), "drm 1.1.0 20060810\n").expect("the version");
            Self(root)
        }

        /// A connector, its three files as the kernel writes them.
        fn connector(&self, entry: &str, status: &str, enabled: &str, dpms: &str) -> PathBuf {
            let dir = self.0.join("class/drm").join(entry);
            std::fs::create_dir_all(&dir).expect("the connector");
            for (file, value) in [("status", status), ("enabled", enabled), ("dpms", dpms)] {
                std::fs::write(dir.join(file), format!("{value}\n")).expect("a connector file");
            }
            dir
        }
    }

    impl Drop for Sys {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_lit_screen_reads_lit() {
        let sys = Sys::new();
        sys.connector("card1-DP-3", "connected", "enabled", "On");
        assert_eq!(screen_lit(&sys.0, "DP-3"), Some(true));
    }

    #[test]
    fn a_screen_asleep_reads_off() {
        // as a connector reads once the compositor has turned its screen off
        let sys = Sys::new();
        sys.connector("card1-DP-3", "connected", "disabled", "Off");
        assert_eq!(screen_lit(&sys.0, "DP-3"), Some(false));
        sys.connector("card1-DP-2", "connected", "enabled", "Standby");
        assert_eq!(screen_lit(&sys.0, "DP-2"), Some(false));
    }

    #[test]
    fn a_disconnected_screen_reads_off() {
        // unplugged, or switched off at its button with its link dropped;
        // its `dpms` stays `On`
        let sys = Sys::new();
        sys.connector("card1-DP-1", "disconnected", "disabled", "On");
        assert_eq!(screen_lit(&sys.0, "DP-1"), Some(false));
    }

    #[test]
    fn every_screen_off_takes_them_all() {
        let sys = Sys::new();
        assert!(!every_screen_off(&sys.0), "no screen found");
        sys.connector("card1-DP-1", "connected", "disabled", "Off");
        sys.connector("card1-HDMI-A-1", "disconnected", "disabled", "Off");
        sys.connector("card1-Writeback-1", "unknown", "disabled", "On");
        assert!(every_screen_off(&sys.0));
        sys.connector("card0-DP-2", "connected", "disabled", "On");
        assert!(!every_screen_off(&sys.0), "one unknown, on another card");
        sys.connector("card0-DP-2", "connected", "enabled", "On");
        assert!(!every_screen_off(&sys.0), "one lit");
        assert!(!every_screen_off(&sys.0.join("missing")), "no /sys");
    }

    #[test]
    fn on_but_disabled_is_unknown() {
        // a driver that does not keep `enabled` current
        let sys = Sys::new();
        sys.connector("card0-DP-1", "connected", "disabled", "On");
        assert_eq!(screen_lit(&sys.0, "DP-1"), None);
    }

    #[test]
    fn an_unknown_status_reads_as_connected() {
        // a connector the kernel cannot probe: its other two files decide
        let sys = Sys::new();
        sys.connector("card0-DVI-I-1", "unknown", "enabled", "On");
        assert_eq!(screen_lit(&sys.0, "DVI-I-1"), Some(true));
        sys.connector("card0-DVI-I-2", "unknown", "disabled", "Off");
        assert_eq!(screen_lit(&sys.0, "DVI-I-2"), Some(false));
        // as a writeback connector reads
        sys.connector("card0-Writeback-1", "unknown", "disabled", "On");
        assert_eq!(screen_lit(&sys.0, "Writeback-1"), None);
        // a status the kernel does not print today: unknown, never lit
        sys.connector("card0-DP-9", "detached", "enabled", "On");
        assert_eq!(screen_lit(&sys.0, "DP-9"), None);
        sys.connector("card0-DP-8", "", "enabled", "On");
        assert_eq!(screen_lit(&sys.0, "DP-8"), None);
    }

    #[test]
    fn mutter_s_hdmi_name_finds_the_hdmi_a_connector() {
        let sys = Sys::new();
        sys.connector("card0-HDMI-A-1", "connected", "enabled", "On");
        assert_eq!(screen_lit(&sys.0, "HDMI-1"), Some(true));
        assert_eq!(screen_lit(&sys.0, "HDMI-A-1"), Some(true));
        assert_eq!(screen_lit(&sys.0, "HDMI-2"), None);
        assert_eq!(screen_lit(&sys.0, "HDMI-"), None);
    }

    #[test]
    fn a_name_with_no_connector_is_unknown() {
        let sys = Sys::new();
        sys.connector("card1-DP-10", "connected", "enabled", "On");
        sys.connector("card1-eDP-1", "connected", "enabled", "On");
        assert_eq!(screen_lit(&sys.0, "DP-1"), None, "not DP-10");
        assert_eq!(screen_lit(&sys.0, "WL-1"), None, "a nested session's output");
        assert_eq!(screen_lit(&sys.0, "card1"), None);
        assert_eq!(screen_lit(&sys.0, ""), None);
        assert_eq!(screen_lit(&sys.0.join("missing"), "DP-10"), None, "no /sys");
    }

    #[test]
    fn an_unreadable_file_is_unknown() {
        let sys = Sys::new();
        let dir = sys.connector("card1-DP-3", "connected", "enabled", "On");
        std::fs::remove_file(dir.join("enabled")).expect("enabled removed");
        assert_eq!(screen_lit(&sys.0, "DP-3"), None, "enabled missing");
        // a folder where the file should be: read_to_string fails
        std::fs::create_dir(dir.join("enabled")).expect("a folder");
        assert_eq!(screen_lit(&sys.0, "DP-3"), None);
        std::fs::remove_file(dir.join("status")).expect("status removed");
        std::fs::create_dir(dir.join("status")).expect("a folder");
        assert_eq!(screen_lit(&sys.0, "DP-3"), None, "status unreadable");
    }

    #[test]
    fn entries_that_are_no_connector_are_left_aside() {
        assert_eq!(connector_name("card1-DP-3"), Some("DP-3"));
        assert_eq!(connector_name("card12-HDMI-A-1"), Some("HDMI-A-1"));
        assert_eq!(connector_name("card1"), None);
        assert_eq!(connector_name("card-DP-1"), None);
        assert_eq!(connector_name("cardx-DP-1"), None);
        assert_eq!(connector_name("card1-"), None);
        assert_eq!(connector_name("renderD128"), None);
        assert_eq!(connector_name("version"), None);
    }
}
