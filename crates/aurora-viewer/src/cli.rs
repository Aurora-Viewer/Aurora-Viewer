// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/app_settings/cmd_line.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   newview/llloginhandler.cpp, newview/llloginhandler.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Command-line arguments. Most test switches are environment variables
//! (`AURORA_DEMO`, `AURORA_CAPTURE`...: see the README); the command line
//! carries what identifies one running instance, and where and as whom it
//! starts (the Legacy Viewer's `--grid`, `--loginuri`, `--login` and the
//! startup SLURL of app_settings/cmd_line.xml).

use std::sync::{Mutex, OnceLock};

#[derive(Debug, Default)]
pub struct Cli {
    /// `--title <text>`: shown after the viewer's name and version
    /// and used to name the log, so parallel test windows can be told apart.
    pub title: Option<String>,
    /// Process-only language override for demos and captures.
    pub language: Option<String>,
    /// Additional cap for this process only, including captures and online tests.
    pub fps_limit: Option<u32>,
    /// `--vr`: enter VR once the world shows (the restart that the VR
    /// button offers when the headset came after startup passes it).
    pub vr: bool,
    pub vr_mode: crate::camera::VrView,
    /// `--grid <name>` or `--loginuri <uri>` (CmdLineGridChoice,
    /// CmdLineLoginURI): the grid the login screen starts on.
    pub grid: Option<Grid>,
    /// The startup SLURL (CmdLineLoginLocation): `--url <slurl>`, `-url`
    /// (the form the system's `secondlife:` handler passes) or a bare
    /// argument. Like the Legacy Viewer's `last_option`, nothing after it is
    /// read: a link opened from a web page cannot slip other options in.
    pub url: Option<String>,
    /// `--login <first> <last>` (UserLoginInfoCmdLine without its password),
    /// taken once by the login screen (`take_login`).
    login: Mutex<Option<Login>>,
    /// `--uninstall`: remove what the viewer registered on this computer,
    /// print what it did and exit, without a window (`uninstall.rs`).
    pub uninstall: bool,
    /// `--mcp`: start the local Model Context Protocol (MCP) server.
    pub mcp: bool,
    /// `--mcp-port <port>`: port for the local MCP server (defaults to 3847).
    pub mcp_port: Option<u16>,
    /// `--autologin`: log in immediately using the active saved account.
    pub autologin: bool,
    /// `--headless`: run without a window or GPU renderer (implies `--mcp`).
    pub headless: bool,
    /// `--offscreen-gpu`: run headless with a windowless offscreen GPU renderer for screenshots.
    pub offscreen_gpu: bool,
    /// `--packaged`: what `AURORA_PACKAGED=1` says (`updater::packaged`),
    /// for the link entry a packaged viewer registers (`url_scheme.rs`): a
    /// link opened while Aurora is closed starts the executable, not the
    /// package's launcher that sets the variable.
    pub packaged: bool,
    /// `--safe`: start with the safe graphics (the Potato level), the
    /// settings before kept aside for the login screen to offer back
    /// (`app/safe_graphics.rs`): a way out of graphics that leave the window
    /// black, which reinstalling does not reset. The Second Life viewer,
    /// Firestorm and Alchemy list `--safe` (SafeMode, app_settings/
    /// cmd_line.xml) for their "safe" feature mask (`LLFeatureManager::
    /// setSafe`), which none of them calls today.
    pub safe: bool,
    help: bool,
    version: bool,
    error: Option<McpPortError>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum McpPortError {
    Missing,
    Invalid(String),
}

/// The grid named by `--grid` or `--loginuri`.
#[derive(Debug, Clone, PartialEq)]
pub enum Grid {
    SecondLife,
    SecondLifeBeta,
    /// Another grid's login URI.
    LoginUri(String),
    /// A name or nickname from the saved grid catalogue.
    Named(String),
}

/// `--login`: the account to log in with as soon as the login screen opens
/// (LLLoginHandler::loadSavedUserLoginInfo, AutoLogin). Stricter than the
/// Legacy Viewer, which also takes the password here: Aurora never reads one
/// from the command line, the remembered password is the only one used.
#[derive(Clone, Debug, PartialEq)]
pub struct Login {
    pub first: String,
    pub last: String,
}

/// The `--login` account, once.
pub fn take_login() -> Option<Login> {
    get().login.lock().ok()?.take()
}

static CLI: OnceLock<Cli> = OnceLock::new();

/// The parsed arguments (parsed on first use).
pub fn get() -> &'static Cli {
    CLI.get_or_init(|| {
        let cli = parse(std::env::args().skip(1));
        aurora_i18n::select("default", cli.language.as_deref());
        if let Some(err) = cli.error.as_ref() {
            #[cfg(windows)]
            crate::uninstall::attach_console();
            let message = match err {
                McpPortError::Missing => aurora_i18n::tr!("cli-mcp-port-missing").to_owned(),
                McpPortError::Invalid(value) => aurora_i18n::tr!("cli-mcp-port-invalid", value = value.as_str()),
            };
            eprintln!("aurora-viewer: {message}");
            std::process::exit(2);
        }
        if cli.help {
            #[cfg(windows)]
            crate::uninstall::attach_console();
            let languages = aurora_i18n::available_languages()
                .map(|(code, _)| code)
                .collect::<Vec<_>>()
                .join(", ");
            println!("{}", aurora_i18n::tr!("cli-usage-text-mcp", languages = languages));
            std::process::exit(0);
        }
        if cli.version {
            #[cfg(windows)]
            crate::uninstall::attach_console();
            println!("{}", aurora_i18n::tr!("common-aurora-viewer", value0 = aurora_version::version()));
            std::process::exit(0);
        }
        cli
    })
}

fn parse(args: impl Iterator<Item = String>) -> Cli {
    let mut cli = Cli::default();
    let mut args = args.peekable();
    while let Some(a) = args.next() {
        if a == "-h" || a == "--help" {
            cli.help = true;
        } else if a == "-V" || a == "--version" {
            cli.version = true;
        } else if a == "--uninstall" {
            cli.uninstall = true;
        } else if let Some(value) = a.strip_prefix("--language=") {
            cli.language = Some(value.to_owned());
        } else if a == "--language" {
            if args.peek().is_some_and(|value| !value.starts_with('-')) {
                cli.language = args.next();
            }
        } else if let Some(v) = a.strip_prefix("--title=") {
            cli.title = Some(v.to_owned());
        } else if a == "--title" {
            cli.title = args.next();
        } else if a == "--vr" {
            cli.vr = true;
        } else if a == "--packaged" {
            cli.packaged = true;
        } else if a == "--safe" {
            cli.safe = true;
        } else if let Some(mode) = a.strip_prefix("--vr-mode=") {
            cli.vr_mode = match mode {
                "avatar" => crate::camera::VrView::Avatar,
                "flycam" => crate::camera::VrView::Flycam,
                _ => crate::camera::VrView::FirstPerson,
            };
        } else if a == "--mcp" {
            cli.mcp = true;
        } else if a == "--headless" {
            cli.headless = true;
            cli.mcp = true;
        } else if a == "--offscreen-gpu" {
            cli.headless = true;
            cli.offscreen_gpu = true;
            cli.mcp = true;
        } else if a == "--autologin" || a == "-autologin" {
            cli.autologin = true;
        } else if let Some(v) = a.strip_prefix("--mcp-port=") {
            match parse_mcp_port(Some(v)) {
                Ok(port) => {
                    cli.mcp_port = Some(port);
                    cli.mcp = true;
                }
                Err(err) => {
                    cli.error.get_or_insert(err);
                }
            }
        } else if a == "--mcp-port" {
            let next = args.peek().filter(|v| !v.starts_with('-')).cloned();
            if next.is_some() {
                args.next();
            }
            match parse_mcp_port(next.as_deref()) {
                Ok(port) => {
                    cli.mcp_port = Some(port);
                    cli.mcp = true;
                }
                Err(err) => {
                    cli.error.get_or_insert(err);
                }
            }
        } else if let Some(v) = a.strip_prefix("--fps-limit=") {
            cli.fps_limit = parse_fps_limit(v);
        } else if a == "--fps-limit" {
            cli.fps_limit = args.next().as_deref().and_then(parse_fps_limit);
        } else if let Some(v) = a.strip_prefix("--grid=") {
            cli.grid = parse_grid(v);
        } else if a == "--grid" {
            cli.grid = args.next().as_deref().and_then(parse_grid);
        } else if let Some(v) = a.strip_prefix("--loginuri=") {
            cli.grid = parse_login_uri(v);
        } else if a == "--loginuri" {
            cli.grid = args.next().as_deref().and_then(parse_login_uri);
        } else if a == "--login" {
            let mut tokens = (&mut args).take(2).collect::<Vec<_>>();
            if tokens.len() == 2 && tokens.iter().all(|t| !t.trim().is_empty()) {
                let last = tokens.pop().unwrap_or_default();
                let first = tokens.pop().unwrap_or_default();
                cli.login = Mutex::new(Some(Login {
                    first: first.trim().to_owned(),
                    last: last.trim().to_owned(),
                }));
                // The Legacy Viewer's third value, the password: a password
                // on the command line shows in the process list, the shell
                // history and launcher logs, so it is read past and dropped,
                // never stored. A startup SLURL or an option is not one.
                if args.peek().is_some_and(|next| is_legacy_password(next)) {
                    args.next();
                    eprintln!("{}", aurora_i18n::tr!("cli-login-password-ignored"));
                }
            } else {
                eprintln!("{}", aurora_i18n::tr!("cli-login-requires-two-values"));
            }
        } else if let Some(v) = a.strip_prefix("--url=") {
            cli.url = Some(v.to_owned());
            break;
        } else if a == "--url" || a == "-url" || a == "--slurl" {
            cli.url = args.next();
            break;
        } else if !a.starts_with('-') {
            // the positional SLURL of cmd_line.xml (`slurl`)
            cli.url = Some(a);
            break;
        }
    }
    cli.title = cli.title.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty());
    cli.language = cli.language.map(|value| value.trim().to_owned()).filter(|value| !value.is_empty());
    cli.url = cli.url.map(|u| u.trim().to_owned()).filter(|u| !u.is_empty());
    cli
}

fn parse_mcp_port(value: Option<&str>) -> Result<u16, McpPortError> {
    let raw = value
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('-'))
        .ok_or(McpPortError::Missing)?;
    let port = raw.parse::<u16>().map_err(|_| McpPortError::Invalid(raw.to_owned()))?;
    if port == 0 {
        return Err(McpPortError::Invalid("0".to_owned()));
    }
    Ok(port)
}

/// The value after `--login <first> <last>` that the Legacy Viewer reads as
/// the password: anything that is neither an option nor a startup SLURL (a
/// link has a scheme, `secondlife:` or `hop:` included).
fn is_legacy_password(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    !value.starts_with('-') && !lower.contains("://") && !lower.starts_with("secondlife:") && !lower.starts_with("hop:")
}

/// `--grid`: the names the Legacy Viewer's grid manager knows for the two
/// Second Life grids (agni / aditi, their login hosts), or a login URI.
fn parse_grid(value: &str) -> Option<Grid> {
    let name = value.trim().to_ascii_lowercase();
    match name.as_str() {
        "agni" | "secondlife" | "second life" | "sl" | "main" | "util.agni.lindenlab.com" => Some(Grid::SecondLife),
        "aditi" | "beta" | "secondlife_beta" | "util.aditi.lindenlab.com" => Some(Grid::SecondLifeBeta),
        _ if name.starts_with("http://") || name.starts_with("https://") => parse_login_uri(value),
        _ if !name.is_empty() => Some(Grid::Named(value.trim().to_owned())),
        _ => None,
    }
}

/// `--loginuri`: the two Second Life grids keep their own choice, any
/// other URI is a custom grid.
fn parse_login_uri(value: &str) -> Option<Grid> {
    let uri = value.trim();
    if uri.is_empty() {
        return None;
    }
    Some(if uri.eq_ignore_ascii_case(aurora_net::login::SL_MAIN_GRID) {
        Grid::SecondLife
    } else if uri.eq_ignore_ascii_case(aurora_net::login::SL_BETA_GRID) {
        Grid::SecondLifeBeta
    } else {
        Grid::LoginUri(uri.to_owned())
    })
}

fn parse_fps_limit(value: &str) -> Option<u32> {
    let limit = value.trim().parse::<u32>().ok().filter(|fps| (1..=500).contains(fps));
    if limit.is_none() {
        eprintln!(
            "{}",
            aurora_i18n::tr!("cli-fps-limit-requires-a-value-between-1-and-500").to_owned()
        );
    }
    limit
}

/// The tag an automated test window carries in its title
/// (`scripts/automation-window-border.ps1` looks for the same text).
pub const AUTOMATION_TAG: &str = "[AUTOMATION - DO NOT TOUCH]";

/// Whether `title` is that of an automated test (docs/TESTING.md).
pub fn automation_title(title: &str) -> bool {
    title.contains(AUTOMATION_TAG)
}

/// The window title, ending with the build profile ("(Dev)", "(Release)",
/// "(Debug)"): test windows of different builds can be told apart.
pub fn window_title() -> String {
    window_title_parts().render(None)
}

/// The parts of the window title, for the account's name to be added.
pub(crate) fn window_title_parts() -> TitleParts<'static> {
    title_with(get().title.as_deref(), env!("AURORA_BUILD_PROFILE"), aurora_version::version())
}

pub(crate) struct TitleParts<'a> {
    version: &'a str,
    custom: Option<&'a str>,
    profile: Option<&'static str>,
}

impl TitleParts<'_> {
    pub(crate) fn render(&self, account: Option<&str>) -> String {
        // In an authenticated title the profile describes the version, and
        // the account is the last part of the base title.
        let profiled_version;
        let version = if let (Some(_), Some(profile)) = (account, self.profile) {
            profiled_version = format!("{} ({profile})", self.version);
            profiled_version.as_str()
        } else {
            self.version
        };
        let mut base = match self.custom {
            Some(t) => aurora_i18n::tr!("cli-aurora-viewer-2", version = version, t = t),
            None => aurora_i18n::tr!("cli-aurora-viewer", version = version),
        };
        match (account, self.profile) {
            (Some(account), _) => {
                base.push_str(aurora_i18n::tr!("window-title-account-separator"));
                base.push_str(account);
                base
            }
            (None, Some(profile)) => format!("{base} ({profile})"),
            (None, None) => base,
        }
    }
}

/// The viewer's identity on the Linux desktop: Wayland app_id, X11
/// WM_CLASS, and the name of `packaging/linux/aurora-viewer.desktop`, whose
/// `StartupWMClass` repeats it. The panel and the dock match the window to
/// that file (name, icon, pinning) only when the two agree. The executable's
/// name, which X11 used by default: X11 desktops see no change. The Legacy
/// Viewer's `com.secondlife.indra.viewer` is shared by every viewer of its
/// family, so Aurora does not take it.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub const DESKTOP_ID: &str = "aurora-viewer";

/// Window attributes with the [`DESKTOP_ID`] on Linux; elsewhere unchanged.
pub fn with_desktop_id(attrs: winit::window::WindowAttributes) -> winit::window::WindowAttributes {
    #[cfg(target_os = "linux")]
    {
        // one field behind both traits: the Wayland app_id is `general`,
        // the X11 WM_CLASS is (`instance`, `general`)
        use winit::platform::wayland::WindowAttributesExtWayland;
        attrs.with_name(DESKTOP_ID, DESKTOP_ID)
    }
    #[cfg(not(target_os = "linux"))]
    attrs
}

pub(crate) fn title_with<'a>(custom: Option<&'a str>, profile_dir: &str, version: &'a str) -> TitleParts<'a> {
    TitleParts {
        version,
        custom,
        profile: profile_label(profile_dir),
    }
}

/// Label of a cargo profile from its target directory (`dev` builds into
/// `debug`; `debugging` is aurora-tools' debug viewer).
pub fn profile_label(dir: &str) -> Option<&'static str> {
    match dir {
        "release" => Some("Release"),
        "debug" => Some("Dev"),
        "debugging" => Some(aurora_i18n::tr!("common-debug")),
        "ci" => Some("CI"),
        _ => None,
    }
}

/// The title as a file-name part: letters, digits and dashes.
pub fn title_slug() -> Option<String> {
    let t = get().title.as_ref()?;
    let slug: String = t
        .chars()
        .map(|c| if c.is_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    (!slug.is_empty()).then_some(slug)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_automated_test_is_told_by_the_tag_anywhere_in_its_title() {
        // the tag of docs/TESTING.md
        assert!(automation_title("Test my-task [AUTOMATION - DO NOT TOUCH]"));
        assert!(!automation_title("Test my-task"));
    }

    #[test]
    fn uninstall_is_a_flag_and_a_link_cannot_carry_it() {
        assert!(parse(["--uninstall"].into_iter().map(String::from)).uninstall);
        assert!(parse(["--language", "fr", "--uninstall"].into_iter().map(String::from)).uninstall);
        // nothing after the link is read: a web page cannot slip it in
        let cli = parse(["-url", "secondlife://Region/1/2/3", "--uninstall"].into_iter().map(String::from));
        assert!(!cli.uninstall);
        assert!(!parse(std::iter::empty()).uninstall);
    }

    #[test]
    fn packaged_is_a_flag_and_a_link_cannot_carry_it() {
        assert!(parse(["--packaged", "-url", "secondlife://Region/1/2/3"].into_iter().map(String::from)).packaged);
        assert!(parse(["--safe", "--title", "T"].into_iter().map(String::from)).safe);
        assert!(!parse(["--title", "T"].into_iter().map(String::from)).safe);
        // after a link, nothing is read
        assert!(!parse(["-url", "secondlife://Region/1/2/3", "--safe"].into_iter().map(String::from)).safe);
        let cli = parse(["-url", "secondlife://Region/1/2/3", "--packaged"].into_iter().map(String::from));
        assert!(!cli.packaged);
        assert!(!parse(std::iter::empty()).packaged);
    }

    #[test]
    fn language_forms_and_help_preserve_the_process_override() {
        for arguments in [
            vec!["--language", "en"],
            vec!["--language=en"],
            vec!["--help", "--language", " en "],
        ] {
            let cli = parse(arguments.into_iter().map(String::from));
            assert_eq!(cli.language.as_deref(), Some("en"));
        }
        let cli = parse(["--language", "--title", "Translation test"].into_iter().map(String::from));
        assert_eq!(cli.language, None);
        assert_eq!(cli.title.as_deref(), Some("Translation test"));
        assert_eq!(parse(["--language="].into_iter().map(String::from)).language, None);
    }

    #[test]
    fn title_ends_with_the_build_profile() {
        let title_with = |title: Option<&str>, profile: &str, version: &str| super::title_with(title, profile, version).render(None);
        // the catalogue's own words: a language may join the name, the
        // version and the title another way than " - " (Japanese does), and
        // translate "Debug"
        let named = |version: &str, title: &str| aurora_i18n::tr!("cli-aurora-viewer-2", version = version, t = title);
        let plain = |version: &str| aurora_i18n::tr!("cli-aurora-viewer", version = version);
        assert_eq!(
            title_with(Some("Test ombres"), "debug", "0.2.0"),
            format!("{} (Dev)", named("0.2.0", "Test ombres"))
        );
        assert_eq!(title_with(None, "release", "0.2.0"), format!("{} (Release)", plain("0.2.0")));
        assert_eq!(
            title_with(None, "debugging", "0.2.0"),
            format!("{} ({})", plain("0.2.0"), aurora_i18n::tr!("common-debug"))
        );
        assert_eq!(title_with(Some("X"), "unknown", "0.2.0"), named("0.2.0", "X"));
        assert_eq!(
            title_with(None, "debug", "0.2.0+7.gabcdef123"),
            format!("{} (Dev)", plain("0.2.0+7.gabcdef123"))
        );
    }

    #[test]
    fn title_forms() {
        let cli = parse(["--title", "Test LookAt"].map(String::from).into_iter());
        assert_eq!(cli.title.as_deref(), Some("Test LookAt"));
        let cli = parse(["--title=  Sons  "].map(String::from).into_iter());
        assert_eq!(cli.title.as_deref(), Some("Sons"));
        let cli = parse(["--title", "   "].map(String::from).into_iter());
        assert_eq!(cli.title, None);
    }

    fn args(list: &[&str]) -> Cli {
        parse(list.iter().map(|s| s.to_string()))
    }

    #[test]
    fn startup_slurl_ends_the_arguments() {
        let url = "secondlife://Aurora%20D%C3%A9mo/12/34/56";
        for list in [vec!["-url", url], vec!["--url", url], vec![url]] {
            assert_eq!(args(&list).url.as_deref(), Some(url));
        }
        assert_eq!(args(&[&format!("--url={url}")]).url.as_deref(), Some(url));
        // what the system's handler passes, with options slipped into a link
        let cli = args(&["--title", "T", "-url", url, "--login", "a", "b", "c", "--grid", "aditi"]);
        assert_eq!(cli.url.as_deref(), Some(url));
        assert_eq!(cli.title.as_deref(), Some("T"));
        assert!(cli.login.lock().expect("login").is_none());
        assert_eq!(cli.grid, None);
        assert_eq!(args(&["-url", "  "]).url, None);
    }

    #[test]
    fn grid_names_and_login_uris() {
        assert_eq!(args(&["--grid", "agni"]).grid, Some(Grid::SecondLife));
        assert_eq!(args(&["--grid=Aditi"]).grid, Some(Grid::SecondLifeBeta));
        assert_eq!(args(&["--grid", "My Grid"]).grid, Some(Grid::Named("My Grid".into())));
        assert_eq!(args(&["--grid", "util.aditi.lindenlab.com"]).grid, Some(Grid::SecondLifeBeta));
        assert_eq!(
            args(&["--grid", "http://grid.example:8002/"]).grid,
            Some(Grid::LoginUri("http://grid.example:8002/".into()))
        );
        assert_eq!(args(&["--grid", "nowhere"]).grid, Some(Grid::Named("nowhere".into())));
        assert_eq!(
            args(&["--loginuri", aurora_net::login::SL_BETA_GRID]).grid,
            Some(Grid::SecondLifeBeta)
        );
        assert_eq!(
            args(&["--loginuri=https://login.example/cgi"]).grid,
            Some(Grid::LoginUri("https://login.example/cgi".into()))
        );
    }

    #[test]
    fn login_takes_two_values() {
        let cli = args(&["--login", "Synthetic", "Resident", "--title", "T"]);
        let login = cli.login.lock().expect("login").take().expect("two values");
        assert_eq!((login.first.as_str(), login.last.as_str()), ("Synthetic", "Resident"));
        assert_eq!(cli.title.as_deref(), Some("T"));
        assert!(args(&["--login", "Synthetic"]).login.lock().expect("login").is_none());
    }

    #[test]
    fn login_drops_a_legacy_password_value() {
        // the Legacy Viewer's form: the third value is read past, never kept
        let cli = args(&["--login", "Synthetic", "Resident", "not-a-password", "--title", "T"]);
        let login = cli.login.lock().expect("login").take().expect("two values");
        assert!(!format!("{login:?}").contains("not-a-password"));
        assert_eq!(cli.title.as_deref(), Some("T"));
        assert_eq!(cli.url, None);
        // a startup SLURL after the account is still the SLURL
        let url = "secondlife://Aurora%20D%C3%A9mo/12/34/56";
        assert_eq!(args(&["--login", "Synthetic", "Resident", url]).url.as_deref(), Some(url));
        let hop = "hop://grid.example/a/1/2/3";
        assert_eq!(args(&["--login", "Synthetic", "Resident", hop]).url.as_deref(), Some(hop));
        // an option is not a password
        assert_eq!(
            args(&["--login", "Synthetic", "Resident", "--grid", "aditi"]).grid,
            Some(Grid::SecondLifeBeta)
        );
    }

    #[test]
    fn process_fps_limit_forms_and_invalid_values() {
        assert_eq!(parse_fps_limit("500"), Some(500));
        assert_eq!(parse_fps_limit("30"), Some(30));
        for args in [vec!["--fps-limit", "60"], vec!["--fps-limit=60"]] {
            assert_eq!(parse(args.into_iter().map(String::from)).fps_limit, Some(60));
        }
        for value in ["0", "501", "-1", "nan"] {
            assert_eq!(parse_fps_limit(value), None);
        }
    }

    #[test]
    fn mcp_port_validates_values_and_does_not_swallow_following_flags() {
        let eq_valid = args(&["--mcp-port=3848", "--headless"]);
        assert_eq!(eq_valid.mcp_port, Some(3848));
        assert!(eq_valid.mcp && eq_valid.headless);
        assert!(eq_valid.error.is_none());

        let sp_valid = args(&["--mcp-port", "3849", "--headless"]);
        assert_eq!(sp_valid.mcp_port, Some(3849));
        assert!(sp_valid.mcp && sp_valid.headless);
        assert!(sp_valid.error.is_none());

        let eq_bad = args(&["--mcp-port=wrong", "--headless"]);
        assert_eq!(eq_bad.error, Some(McpPortError::Invalid("wrong".into())));
        assert_eq!(eq_bad.mcp_port, None);
        assert!(eq_bad.headless);

        let missing_before_flag = args(&["--mcp-port", "--headless"]);
        assert_eq!(missing_before_flag.error, Some(McpPortError::Missing));
        assert_eq!(missing_before_flag.mcp_port, None);
        assert!(missing_before_flag.headless, "--headless must not be consumed as port value");

        let zero = args(&["--mcp-port=0"]);
        assert_eq!(zero.error, Some(McpPortError::Invalid("0".into())));
    }
}
