//! Project links shown on the login screen. Empty = not configured yet: the
//! button is shown disabled and nothing is fetched. The README header carries
//! the same Discord and website links: change them there too.
//! Vulpex: the values come from `vulpex_brand::links`, empty until set.

/// Source code repository (GitHub page).
pub const GITHUB: &str = vulpex_brand::links::SOURCE;
/// Issue template chooser, opened in the browser by "Report a bug" (login
/// screen, top bar, Help menu) and by the crash window.
pub const NEW_ISSUE: &str = vulpex_brand::links::NEW_ISSUE;
/// The project's wiki, generated from the guides of `docs/`
/// (`scripts/build-wiki.ps1`): Help › Aurora Viewer wiki.
pub const WIKI: &str = vulpex_brand::links::WIKI;
/// Community Discord invite.
pub const DISCORD: &str = vulpex_brand::links::DISCORD;
/// Project website.
pub const WEBSITE: &str = vulpex_brand::links::WEBSITE;
/// The privacy policy on the website (Preferences › Privacy › Your data).
pub const PRIVACY_POLICY: &str = vulpex_brand::links::PRIVACY_POLICY;
/// News feed: this folder of `main`, hand-edited Markdown files, one
/// `<language>.md` per UI language (`news/` at the repository root). The
/// viewer keeps what it read in its cache as a JSON array of
/// `{"date", "title", "summary", "url"}`.
pub const NEWS_FEED: &str = vulpex_brand::links::NEWS_FEED;
/// Files of the source repository as GitHub serves them unrendered; a branch
/// name and a path follow.
pub const RAW_FILES: &str = vulpex_brand::links::RAW_FILES;
