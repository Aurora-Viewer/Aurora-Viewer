//! Project links shown on the login screen. Empty = not configured yet: the
//! button is shown disabled and nothing is fetched. The README's buttons lead
//! to the same website and Discord invite: change them there too.

/// Source code repository (GitHub page).
pub const GITHUB: &str = "https://github.com/Aurora-Viewer/Aurora-Viewer";
/// Issue template chooser, opened in the browser by "Report a bug" (login
/// screen, top bar, Help menu) and by the crash window.
pub const NEW_ISSUE: &str = "https://github.com/Aurora-Viewer/Aurora-Viewer/issues/new/choose";
/// The project's wiki, generated from the guides of `docs/`
/// (`scripts/build-wiki.ps1`): Help › Aurora Viewer wiki.
pub const WIKI: &str = "https://github.com/Aurora-Viewer/Aurora-Viewer/wiki";
/// "Web pages and video" of `docs/LINUX.md` on the wiki: how to let the
/// built-in browser protect itself where the system refuses it.
pub const LINUX_WEB_PAGES: &str = "https://github.com/Aurora-Viewer/Aurora-Viewer/wiki/Installing-on-Linux#web-pages-and-video";
/// Community Discord invite.
pub const DISCORD: &str = "https://discord.gg/TK4nbMGmKt";
/// Project website. Its former address, aurora-viewer.org, sends each page to
/// the same one here. `link_trust` trusts both.
pub const WEBSITE: &str = "https://auroraviewer.com";
/// The privacy policy on the website (Preferences › Privacy › Your data).
pub const PRIVACY_POLICY: &str = "https://auroraviewer.com/privacy/";
/// News feed: this folder of `main`, hand-edited Markdown files, one
/// `<language>.md` per UI language (`news/` at the repository root). The
/// viewer keeps what it read in its cache as a JSON array of
/// `{"date", "title", "summary", "url"}`.
pub const NEWS_FEED: &str = "https://raw.githubusercontent.com/Aurora-Viewer/Aurora-Viewer/main/news/";
/// Files of the source repository as GitHub serves them unrendered; a branch
/// name and a path follow.
pub const RAW_FILES: &str = "https://raw.githubusercontent.com/Aurora-Viewer/Aurora-Viewer/";
