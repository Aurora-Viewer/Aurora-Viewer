//! OpenXR layers of other programs kept out of the viewer's process.
//!
//! A program can register an implicit OpenXR layer, which the OpenXR loader
//! puts into every program that opens VR. OpenKneeboard's crashes the viewer
//! (#7236, and #4158 before it): when a VR session ends, its
//! `xrDestroySession` deletes its Vulkan reader, whose destructor
//! (`SHM::Vulkan::CachedReader`, src/lib/SHM/Vulkan.cpp, the same in 1.12.10
//! and 1.12.16) calls through a pointer that is set only once OpenKneeboard
//! had a page to show in the headset. A session that ends before that, or
//! that fails to start, ends the viewer. (Their master branch has another
//! reader, without that call, which 1.12.16 does not have: once a release
//! has it, this entry can be tried without.)
//!
//! The loader leaves an implicit layer out when the variable its manifest
//! names (`disable_environment`) exists, whatever its value
//! (`ApiLayerManifestFile::CreateIfValid`, src/loader/manifest_file.cpp of
//! the OpenXR SDK). It reads the environment again each time it looks for
//! layers, so [`disable`] sets the variable at the start of `main`, before
//! any thread and any use of OpenXR. The child processes inherit it, "Restart
//! in VR" included. The Second Life viewer, Firestorm and Alchemy call OpenXR
//! nowhere (a build option, off by default, links its loader): there is
//! nothing to compare with.
//!
//! OpenKneeboard exists on Windows only: nothing is set elsewhere.
//! `AURORA_OPENXR_LAYERS=keep` leaves the environment as it is, for who wants
//! the kneeboard through OpenXR and takes the crash with it. The Vulkan
//! layers have their own list (`aurora_render::vulkan_layers`).

/// One implicit layer, its program and the variable that keeps it out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layer {
    pub program: &'static str,
    pub name: &'static str,
    pub variable: &'static str,
}

/// Layers known to crash the viewer. Name and variable from the manifest
/// (OpenKneeboard: src/injectables/OpenKneeboard-OpenXR.in.json, with the
/// name the top CMakeLists.txt gives).
pub const CRASHING: &[Layer] = &[Layer {
    program: "OpenKneeboard",
    name: "XR_APILAYER_FREDEMMOTT_OpenKneeboard",
    variable: "DISABLE_XR_APILAYER_FREDEMMOTT_OpenKneeboard",
}];

/// How the log line of the layers kept out starts; the crash report reads
/// their names after it ([`kept_out_in`]).
pub const LOG: &str = "OpenXR layers kept out of the viewer: ";

/// The layers whose variable is to be set: none with
/// `AURORA_OPENXR_LAYERS=keep` (`keep`), nor those whose variable is there
/// already (`is_set`).
fn to_disable(keep: Option<&str>, is_set: impl Fn(&str) -> bool) -> Vec<Layer> {
    if keep.is_some_and(|v| v.trim().eq_ignore_ascii_case("keep")) {
        return Vec::new();
    }
    CRASHING.iter().copied().filter(|l| !is_set(l.variable)).collect()
}

/// The layers the loader leaves out, whoever set their variable: this
/// viewer, the one that restarted it into VR, or the user.
fn kept_out(is_set: impl Fn(&str) -> bool) -> Vec<Layer> {
    CRASHING.iter().copied().filter(|l| is_set(l.variable)).collect()
}

/// Sets the variables of the crashing layers in the process environment and
/// returns the layers kept out, for the log (written once logging is up).
///
/// # Safety
///
/// Must be called before any other thread of the process starts (the
/// first lines of `main`): it changes the environment.
pub unsafe fn disable() -> Vec<Layer> {
    if !cfg!(windows) {
        return Vec::new();
    }
    let is_set = |v: &str| std::env::var_os(v).is_some();
    let keep = std::env::var("AURORA_OPENXR_LAYERS").ok();
    for l in to_disable(keep.as_deref(), is_set) {
        // SAFETY: the caller guarantees that no other thread runs yet, so
        // nothing reads the environment while it changes.
        unsafe { std::env::set_var(l.variable, "1") };
    }
    kept_out(is_set)
}

/// The log line for `layers`, which names the variables: one the user set
/// themself keeps its layer out even with `keep`.
pub fn log_line(layers: &[Layer]) -> String {
    let names: Vec<_> = layers
        .iter()
        .map(|l| format!("{} ({}, {})", l.name, l.program, l.variable))
        .collect();
    format!(
        "{LOG}{} (crashes when VR ends, #7236); AURORA_OPENXR_LAYERS=keep sets no variable",
        names.join(", ")
    )
}

/// The layers kept out in a session, read from its log for the crash
/// report: only the names of [`CRASHING`], never the line's own text.
pub fn kept_out_in(log: &str) -> Option<String> {
    let line = log.lines().find_map(|line| line.split_once(LOG).map(|(_, rest)| rest))?;
    let names: Vec<_> = CRASHING.iter().map(|l| l.name).filter(|name| line.contains(name)).collect();
    (!names.is_empty()).then(|| names.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    const VARIABLE: &str = "DISABLE_XR_APILAYER_FREDEMMOTT_OpenKneeboard";

    fn variables(layers: &[Layer]) -> Vec<&'static str> {
        layers.iter().map(|l| l.variable).collect()
    }

    #[test]
    fn openkneeboard_is_kept_out_by_its_manifest_variable() {
        assert_eq!(variables(&to_disable(None, |_| false)), [VARIABLE]);
        assert_eq!(variables(&to_disable(Some("other"), |_| false)), [VARIABLE]);
        assert_eq!(CRASHING[0].name, "XR_APILAYER_FREDEMMOTT_OpenKneeboard");
    }

    #[test]
    fn the_variable_is_set_on_windows_alone() {
        // SAFETY: Windows guards the environment with a lock of its own, so
        // the other tests' threads may run; elsewhere nothing is changed.
        let off = unsafe { disable() };
        assert_eq!(off, if cfg!(windows) { CRASHING } else { &[] });
        assert_eq!(std::env::var_os(VARIABLE).is_some(), cfg!(windows));
    }

    #[test]
    fn keep_and_a_variable_already_set_change_nothing() {
        assert!(to_disable(Some("keep"), |_| false).is_empty());
        assert!(to_disable(Some(" KEEP "), |_| false).is_empty());
        assert!(to_disable(None, |v| v == VARIABLE).is_empty());
    }

    #[test]
    fn a_viewer_restarted_into_vr_still_says_what_is_kept_out() {
        // it inherits the variable: nothing to set, the layer is out all the same
        let inherited = |v: &str| v == VARIABLE;
        assert!(to_disable(None, inherited).is_empty());
        assert_eq!(variables(&kept_out(inherited)), [VARIABLE]);
        assert!(kept_out(|_| false).is_empty());
    }

    #[test]
    fn the_crash_report_reads_the_layers_back_from_the_log() {
        let log = format!(
            "[t INFO  aurora_viewer] start\n[t INFO  aurora_viewer] {}\n[t INFO  aurora_viewer] next\n",
            log_line(CRASHING)
        );
        assert_eq!(kept_out_in(&log).as_deref(), Some("XR_APILAYER_FREDEMMOTT_OpenKneeboard"));
        assert_eq!(kept_out_in("[t INFO  aurora_viewer] start\n"), None);
        // nothing of the line but a known name
        assert_eq!(kept_out_in(&format!("[t INFO  aurora_viewer] {LOG}/home/someone\n")), None);
    }
}
