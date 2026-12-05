//! Vulpex: the fork's own code, kept apart from Aurora's so that syncing with
//! Aurora conflicts only on the short hooks left in Aurora's files.
//!
//! - `combat`: the Combat 2.0 model, its network messages and its HUD.
//! - `crash`: the crash window's copy of the report, in place of GitHub.
//! - `fonts`: the display face of the login stage (Roboto Condensed).
//! - `settings`: the upgrades of older Combat settings.
//! - `theme`: the default skin colours, in the brand palette.
//! - `ui`: the Combat windows and their pages.
//! - `app_hooks.rs`, `map_export.rs`, `bridge_hooks.rs`, `login_stage.rs` and
//!   `minimap_tests.rs` are children of Aurora modules (`app`,
//!   `world::bridge`, `ui::login::carousel`, `ui::minimap`),
//!   attached there with `#[path]`, because they reach
//!   those modules' private items.
//!
//! Aurora's code reaches these through `crate::combat` (re-exported in
//! `main.rs`) and `crate::ui::combat_*` (re-exported in `ui/mod.rs`).

pub(crate) mod combat;
pub(crate) mod crash;
pub(crate) mod fonts;
pub(crate) mod settings;
pub(crate) mod theme;
pub(crate) mod ui;
