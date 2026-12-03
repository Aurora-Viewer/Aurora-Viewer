//! Vulpex's share of `settings.json`: the upgrades of older Combat settings,
//! run from Aurora's `Settings::load_from` and `sanitized` through one-line
//! hooks.

use std::path::Path;

/// Before serde reads the file: back up a profile written by an older Combat
/// build once, and turn its old ping sharing switches into the ping audience.
pub(crate) fn before_load(value: &mut serde_json::Value, path: &Path) {
    if let Some(tactical) = value
        .get_mut("maps")
        .and_then(|m| m.get_mut("tactical"))
        .and_then(|t| t.as_object_mut())
        && !tactical.contains_key("library")
    {
        backup(path, "pre-combat-workspace.json", "combat workspace");
        if !tactical.contains_key("ping_audience") {
            let audience = if tactical.get("share").and_then(|v| v.as_bool()) != Some(true) {
                0
            } else if tactical.get("share_group").and_then(|v| v.as_bool()) == Some(true) {
                2
            } else {
                1
            };
            tactical.insert("ping_audience".into(), serde_json::json!(audience));
        }
    }
    if value
        .get("combat")
        .is_some_and(|v| v.get("hitmarker").is_some() || v.get("hit_sound").is_some())
    {
        backup(path, "pre-combat.json", "combat");
    }
}

/// After the settings are read: the Combat values' own upgrades and bounds.
pub(crate) fn sanitize(settings: &mut crate::settings::Settings) {
    settings.combat.migrate_rewards();
    settings.maps.tactical.migrate_audience();
    settings.maps.tactical.allies.sanitize();
}

/// Copy the settings file beside itself once, before an upgrade rewrites it.
fn backup(path: &Path, extension: &str, what: &str) {
    let backup = path.with_extension(extension);
    if !backup.exists()
        && let Err(error) = std::fs::copy(path, &backup)
    {
        log::warn!("{what} settings backup failed: {error}");
    }
}
