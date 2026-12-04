//! Vulpex's identity, in one place: the name the grid and web servers see,
//! the project's links, and which of Aurora Viewer's online services a
//! Vulpex build may use. Aurora's crates read these constants instead of
//! their own literals, through one-line hooks, so that a sync with Aurora
//! keeps Vulpex from reaching Aurora's servers.
//!
//! A link left empty is not configured: the viewer hides what would open it
//! and fetches nothing.

/// The full name as a literal, for `concat!`.
#[macro_export]
macro_rules! name {
    () => {
        "Vulpex Viewer"
    };
}

/// The User-Agent product token of every HTTP request, as a literal for
/// `concat!`: `VulpexViewer/<version>`. Linden Lab's Third Party Viewer
/// policy asks a viewer to identify itself honestly.
#[macro_export]
macro_rules! user_agent_product {
    () => {
        "VulpexViewer"
    };
}

/// The viewer's full name.
pub const NAME: &str = name!();

/// Vulpex's login mark and dark stage, kept separate from upstream theme defaults.
pub mod colors {
    pub const COPPER: &str = "#F18B53";
    pub const APRICOT: &str = "#FFD1A8";
    pub const GRAPHITE: &str = "#191C20";
    pub const CHALK: &str = "#FAF5EF";
}

/// The viewer's short name.
pub const SHORT_NAME: &str = "Vulpex";

/// The login channel (LLVersionInfo's channel): how the grid, its viewer
/// statistics and its currency service know this viewer.
pub const LOGIN_CHANNEL: &str = name!();

/// Vulpex's own folders, apart from an Aurora Viewer installed on the same
/// computer (settings, cache, logs, media plugins): `directories`'
/// qualifier, organisation and application, so `%APPDATA%\KRS\Vulpex` and
/// `%LOCALAPPDATA%\KRS\Vulpex` on Windows. The caller depends on
/// `directories`.
#[macro_export]
macro_rules! project_dirs {
    () => {
        ::directories::ProjectDirs::from("org", "KRS", "Vulpex")
    };
}

/// The folder a cache chosen in the preferences holds (Aurora's
/// `AuroraViewerCache`).
pub const CACHE_ROOT: &str = "VulpexCache";

/// The folder of photos and videos, in the system's Pictures and Videos.
pub const MEDIA_FOLDER: &str = NAME;

/// The system credential store's service names (saved logins, MFA, proxy,
/// the disk cache key, a crash report authorization): Vulpex never reads or
/// removes Aurora's. The others add a suffix: `concat!(name!(), " MFA")`.
pub const CREDENTIALS: &str = name!();

/// The Windows AppUserModelID of the notifications.
pub const APP_ID: &str = "KRS.Vulpex";

/// The named pipe a second start hands a `secondlife://` link through
/// (`\\.\pipe\<SLURL_PIPE>-<session>`).
pub const SLURL_PIPE: &str = "vulpex-slurl";

/// The project's links. Empty: not configured yet.
pub mod links {
    /// The public source code, which the GPL asks a build to point to.
    pub const SOURCE: &str = "";
    /// The page listing the published releases; a release's notes are at
    /// `<RELEASES>/tag/<tag>`.
    pub const RELEASES: &str = "";
    /// Where players report a bug in the browser.
    pub const NEW_ISSUE: &str = "";
    /// The players' guide.
    pub const WIKI: &str = "";
    /// The community Discord invite: where bug and crash reports go.
    pub const DISCORD: &str = "";
    /// The project's website.
    pub const WEBSITE: &str = "";
    /// The privacy policy.
    pub const PRIVACY_POLICY: &str = "";
    /// The login screen's news: a folder of `<language>.md` files.
    pub const NEWS_FEED: &str = "";
    /// The repository's raw files, under which a test news folder
    /// (`AURORA_NEWS_URL`) must sit.
    pub const RAW_FILES: &str = "";
}

/// Self-update. Off until Vulpex publishes its own signed releases: with
/// Aurora's feed and key, a Vulpex build would replace itself with Aurora.
pub mod updates {
    pub const ENABLED: bool = false;
}

/// Crash and bug reports. Aurora files them on its own GitHub through its
/// GitHub App: never for Vulpex. The crash window copies the report instead,
/// for the player to paste where the Vulpex team reads it
/// ([`links::DISCORD`]).
pub mod reports {
    pub const GITHUB: bool = false;
}

#[cfg(test)]
mod tests {
    #[test]
    fn identity_names_vulpex() {
        assert_eq!(super::NAME, "Vulpex Viewer");
        assert_eq!(super::LOGIN_CHANNEL, super::NAME);
        assert_eq!(user_agent_product!(), "VulpexViewer");
        assert!(super::NAME.starts_with(super::SHORT_NAME));
        assert_ne!(super::CACHE_ROOT, "AuroraViewerCache");
        assert!(!super::SLURL_PIPE.starts_with("aurora"));
    }

    #[test]
    fn links_are_https_or_not_configured() {
        use super::links::*;
        for link in [
            SOURCE,
            RELEASES,
            NEW_ISSUE,
            WIKI,
            DISCORD,
            WEBSITE,
            PRIVACY_POLICY,
            NEWS_FEED,
            RAW_FILES,
        ] {
            assert!(link.is_empty() || link.starts_with("https://"), "{link}");
            assert!(!link.contains("aurora-viewer.org") && !link.contains("Aurora-Viewer/"), "{link}");
        }
        assert!(NEWS_FEED.is_empty() || (NEWS_FEED.starts_with(RAW_FILES) && NEWS_FEED.ends_with('/')));
    }
}
