//! AURORA_DEMO_ABOUT=info|credits|licences|libraries[:end]: Help › About
//! Aurora Viewer opens on its Info tab (the demo region's simulator, the
//! computer read in the background), its Credits tab, its Licences tab or its
//! Libraries tab; `:end` scrolls the tab to its end.

use crate::ui::about::Tab;

/// The tab asked for, if any, and whether to scroll it to its end.
pub fn tab() -> Option<(Tab, bool)> {
    let mode = std::env::var("AURORA_DEMO_ABOUT").ok()?.trim().to_ascii_lowercase();
    let (tab, end) = match mode.split_once(':') {
        Some((tab, rest)) => (tab.to_owned(), rest == "end"),
        None => (mode, false),
    };
    let tab = match tab.as_str() {
        "credits" => Tab::Credits,
        "licences" | "licenses" => Tab::Licences,
        "libraries" => Tab::Libraries,
        _ => Tab::Info,
    };
    Some((tab, end))
}

/// The frame the window opens at.
pub const OPEN: u64 = 600;
