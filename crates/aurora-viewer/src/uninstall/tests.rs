use super::*;

/// A computer in memory: what it holds, and what was asked of it.
#[derive(Default)]
struct Fake {
    links: Vec<String>,
    links_fail: Option<String>,
    notification: Option<String>,
    /// (service, account) entries held.
    secrets: Vec<(String, String)>,
    secret_fail: Option<String>,
    blender: Vec<AddonRemoval>,
    calls: Vec<String>,
}

impl System for Fake {
    fn links(&self) -> Vec<String> {
        self.links.clone()
    }

    fn remove_links(&mut self) -> Result<(), String> {
        self.calls.push("links".into());
        match self.links_fail.clone() {
            Some(e) => Err(e),
            None => {
                self.links.clear();
                Ok(())
            }
        }
    }

    fn notification_id(&self) -> Option<String> {
        self.notification.clone()
    }

    fn remove_notification_id(&mut self) -> Result<(), String> {
        self.calls.push("notification".into());
        self.notification = None;
        Ok(())
    }

    fn delete_secret(&mut self, service: &str, account: &str) -> Result<bool, String> {
        self.calls.push(format!("secret {service} / {account}"));
        if let Some(e) = &self.secret_fail
            && service == crate::cache_key::STORE_ENTRY.0
        {
            return Err(e.clone());
        }
        let before = self.secrets.len();
        self.secrets.retain(|(s, a)| !(s == service && a == account));
        Ok(self.secrets.len() < before)
    }

    fn remove_blender_addon(&mut self) -> Vec<AddonRemoval> {
        self.calls.push("blender".into());
        std::mem::take(&mut self.blender)
    }
}

fn login(grid: &str, user: &str) -> Login {
    Login {
        grid: grid.into(),
        user: user.into(),
    }
}

const AGNI: &str = aurora_net::login::SL_MAIN_GRID;
const ADITI: &str = aurora_net::login::SL_BETA_GRID;

#[test]
fn the_plan_lists_only_what_is_ours_and_each_login_once() {
    let fake = Fake {
        links: vec![r"HKEY_CURRENT_USER\Software\Classes\secondlife".into()],
        notification: Some("AppUserModelId".into()),
        ..Default::default()
    };
    let logins = [
        login(AGNI, "Jane Resident"),
        // the same account, as the store names it: once
        login(AGNI, " jane resident "),
        login(ADITI, "Jane Resident"),
        login(AGNI, "  "),
    ];
    let plan = plan(&fake, &logins);
    assert_eq!(
        plan.parts,
        [
            Part::Links(vec![r"HKEY_CURRENT_USER\Software\Classes\secondlife".into()]),
            Part::NotificationId("AppUserModelId".into()),
            Part::Secret(Secret::CacheKey),
            Part::Secret(Secret::ScriptHistoryKey),
            Part::Secret(Secret::Password(login(AGNI, "Jane Resident"))),
            Part::Secret(Secret::SecondFactor(login(AGNI, "Jane Resident"))),
            Part::Secret(Secret::Password(login(ADITI, "Jane Resident"))),
            Part::Secret(Secret::SecondFactor(login(ADITI, "Jane Resident"))),
            Part::Secret(Secret::CrashReports),
            Part::Secret(Secret::Proxy),
            Part::BlenderAddon,
        ]
    );
    assert!(fake.calls.is_empty(), "planning removes nothing");
}

#[test]
fn another_programs_link_handler_is_never_planned() {
    // `links` lists only the classes that open this executable: none here
    let plan = plan(&Fake::default(), &[]);
    assert!(!plan.parts.iter().any(|p| matches!(p, Part::Links(_) | Part::NotificationId(_))));
    let (steps, _) = run(&plan, &mut Fake::default());
    assert!(steps.iter().all(|(part, _)| !matches!(part, Part::Links(_))));
}

#[test]
fn the_store_entries_are_the_ones_the_viewer_writes() {
    let jane = login(AGNI, "Jane Resident");
    let [password, mfa] = crate::credentials::store_entries(AGNI, "Jane Resident");
    assert_eq!(Secret::Password(jane.clone()).entry(), password);
    assert_eq!(Secret::SecondFactor(jane).entry(), mfa);
    assert_eq!(password.0, "Aurora Viewer");
    assert_eq!(mfa.0, "Aurora Viewer MFA");
    assert_eq!(password.1, format!("{AGNI}|jane resident"));
    assert_eq!(Secret::CacheKey.entry(), ("Aurora Viewer cache", "disk cache key v1".to_owned()));
    assert_eq!(
        Secret::ScriptHistoryKey.entry(),
        (
            crate::ui::scripts::HISTORY_STORE_ENTRY.0,
            crate::ui::scripts::HISTORY_STORE_ENTRY.1.to_owned()
        )
    );
    assert_eq!(Secret::CrashReports.entry(), ("Aurora Viewer GitHub", "crash-reports".to_owned()));
    assert_eq!(Secret::Proxy.entry(), ("Aurora Viewer Proxy", "SOCKS5".to_owned()));
}

#[test]
fn the_run_removes_every_part_and_reports_absent_and_failed_ones() {
    let jane = login(AGNI, "Jane Resident");
    let [password, _] = crate::credentials::store_entries(AGNI, "Jane Resident");
    let mut fake = Fake {
        links: vec!["secondlife".into()],
        links_fail: Some("access denied".into()),
        notification: Some("AppUserModelId".into()),
        secrets: vec![(password.0.to_owned(), password.1.clone())],
        secret_fail: Some("store locked".into()),
        blender: vec![AddonRemoval {
            executable: "blender".into(),
            removed: vec!["profile/aurora_live_mesh".into()],
            backups: None,
            error: None,
        }],
        ..Default::default()
    };
    let plan = plan(&fake, std::slice::from_ref(&jane));
    let (steps, blender) = run(&plan, &mut fake);
    let done: Vec<&Done> = steps.iter().map(|(_, d)| d).collect();
    assert_eq!(
        done,
        [
            // a failure does not stop the rest
            &Done::Failed("access denied".into()),
            &Done::Removed,
            &Done::Failed("store locked".into()),
            // never saved: the script history key
            &Done::Absent,
            &Done::Removed,
            // never saved: the crash reports' and the proxy's credentials
            &Done::Absent,
            &Done::Absent,
            &Done::Absent,
            &Done::Removed,
        ]
    );
    assert_eq!(blender.len(), 1);
    assert!(fake.secrets.is_empty() && fake.notification.is_none());
    assert_eq!(fake.calls.first().map(String::as_str), Some("links"));
    assert_eq!(fake.calls.last().map(String::as_str), Some("blender"));
}

#[test]
fn the_addon_step_follows_the_blenders() {
    let removal = |removed: bool, error: Option<&str>| AddonRemoval {
        executable: "blender".into(),
        removed: if removed { vec!["a".into()] } else { Vec::new() },
        backups: None,
        error: error.map(str::to_owned),
    };
    assert_eq!(addon_done(&[]), Done::Absent);
    assert_eq!(addon_done(&[removal(true, None)]), Done::Removed);
    assert_eq!(addon_done(&[removal(false, None)]), Done::Absent);
    assert_eq!(
        addon_done(&[removal(true, None), removal(false, Some("timed out"))]),
        Done::Failed("blender: timed out".into())
    );
}

#[test]
fn the_remaining_places_exist_and_nest_once() {
    let root = PathBuf::from("profile");
    let candidates = vec![
        (Kind::Settings, root.join("support")),
        (Kind::Cache, root.join("caches")),
        // macOS: the logs and the media plugins live in the settings folder
        (Kind::Logs, root.join("support/logs")),
        (Kind::MediaPlugins, root.join("support/media-plugins")),
        (Kind::ChosenCache, PathBuf::from("D:/cache/AuroraViewerCache")),
        (Kind::Transcripts, PathBuf::from("gone")),
        (Kind::Viewer, PathBuf::new()),
    ];
    let left = remaining(candidates, |p| p != Path::new("gone"));
    assert_eq!(
        left,
        [
            Remaining {
                kinds: vec![Kind::Settings, Kind::Logs, Kind::MediaPlugins],
                path: root.join("support"),
            },
            Remaining {
                kinds: vec![Kind::Cache],
                path: root.join("caches"),
            },
            Remaining {
                kinds: vec![Kind::ChosenCache],
                path: PathBuf::from("D:/cache/AuroraViewerCache"),
            },
        ]
    );
    // an outer folder after its inner ones takes their place
    let left = remaining(
        vec![
            (Kind::Logs, root.join("data/logs")),
            (Kind::Cache, root.join("cache")),
            (Kind::MediaPlugins, root.join("data/media-plugins")),
            (Kind::Settings, root.join("data")),
        ],
        |_| true,
    );
    assert_eq!(left.len(), 2);
    assert_eq!(left[0].path, root.join("data"));
    assert_eq!(left[0].kinds, [Kind::Settings, Kind::Logs, Kind::MediaPlugins]);
    assert_eq!(left[1].kinds, [Kind::Cache]);
}

#[test]
fn a_file_opens_the_folder_that_holds_it() {
    let place = Remaining {
        kinds: vec![Kind::Viewer],
        path: PathBuf::from("viewers/aurora-viewer.exe"),
    };
    assert_eq!(place.folder(|_| false), PathBuf::from("viewers"));
    assert_eq!(place.folder(|_| true), PathBuf::from("viewers/aurora-viewer.exe"));
}

#[test]
fn the_viewer_is_its_bundle_on_macos() {
    assert_eq!(
        viewer_location(Path::new("/Applications/Aurora Viewer.app/Contents/MacOS/aurora-viewer")),
        PathBuf::from("/Applications/Aurora Viewer.app")
    );
    assert_eq!(
        viewer_location(Path::new("viewers/aurora-viewer.exe")),
        PathBuf::from("viewers/aurora-viewer.exe")
    );
}

#[test]
fn paths_are_shown_without_the_user_name() {
    let home = PathBuf::from("people").join("jane");
    let local = home.join("AppData").join("Local");
    let bases = [
        ("%LOCALAPPDATA%", local.clone()),
        ("%USERPROFILE%", home.clone()),
        ("%APPDATA%", PathBuf::new()),
    ];
    let sep = std::path::MAIN_SEPARATOR;
    // the longest base wins
    assert_eq!(
        shown(&local.join("Aurora").join("AuroraViewer"), &bases),
        format!("%LOCALAPPDATA%{sep}{}", Path::new("Aurora").join("AuroraViewer").display())
    );
    assert_eq!(shown(&home.join("Desktop"), &bases), format!("%USERPROFILE%{sep}Desktop"));
    assert_eq!(shown(&home, &bases), "%USERPROFILE%");
    // elsewhere, and an unknown (empty) base matching nothing
    assert_eq!(shown(Path::new("other"), &bases), "other");
}

#[test]
fn the_demo_and_the_tests_never_get_the_computer() {
    assert!(system::for_run().dry_run());
}

#[test]
fn the_printed_report_names_every_part_and_place() {
    let jane = login(AGNI, "Jane Resident");
    let mut fake = Fake::default();
    let plan = plan(&fake, std::slice::from_ref(&jane));
    let (steps, blender) = run(&plan, &mut fake);
    let report = Report {
        steps,
        blender,
        remaining: vec![Remaining {
            kinds: vec![Kind::Settings, Kind::Logs],
            path: PathBuf::from("support"),
        }],
        kept: Vec::new(),
        dry_run: true,
    };
    let text = printed(&report);
    assert!(text.contains(&part_label(&Part::Secret(Secret::Password(jane)))), "{text}");
    assert!(
        text.contains(&format!("{}: support", kinds_label(&[Kind::Settings, Kind::Logs]))),
        "{text}"
    );
    assert!(text.contains(aurora_i18n::tr!("uninstall-dry-run")), "{text}");
    assert!(!report.failed());
}

/// A token of Rust source, enough to read a call: comments and spaces are
/// gone, a string literal of any form (`"…"`, `r#"…"#`, `b"…"`, `br"…"`,
/// `c"…"`, `cr"…"`) is one token with its text, so what it holds is never
/// read as code. A char literal is one token too: dropped, `("x", 'y')`
/// would read as a trailing comma.
#[derive(Debug, PartialEq)]
enum Token {
    Ident(String),
    Str(String),
    Char,
    Punct(char),
}

fn tokens(source: &str) -> Vec<Token> {
    let chars: Vec<char> = source.chars().collect();
    let at = |i: usize| chars.get(i).copied();
    // the text of a quoted string from its opening quote; the index after it
    let quoted = |mut i: usize| {
        let start = i + 1;
        i += 1;
        while i < chars.len() && chars[i] != '"' {
            i += if chars[i] == '\\' { 2 } else { 1 };
        }
        let text: String = chars[start..i.min(chars.len())].iter().collect();
        (text, i + 1)
    };
    // the text of a raw string from its first `#` or quote; the index after it
    let raw = |mut i: usize| {
        let hashes = chars[i..].iter().take_while(|c| **c == '#').count();
        i += hashes + 1;
        let start = i;
        while i < chars.len() && !(chars[i] == '"' && (1..=hashes).all(|k| at(i + k) == Some('#'))) {
            i += 1;
        }
        let text: String = chars[start..i.min(chars.len())].iter().collect();
        (text, i + 1 + hashes)
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c == '/' && at(i + 1) == Some('/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && at(i + 1) == Some('*') {
            // block comments nest in Rust
            let mut depth = 0;
            while i < chars.len() {
                if chars[i] == '/' && at(i + 1) == Some('*') {
                    depth += 1;
                    i += 2;
                } else if chars[i] == '*' && at(i + 1) == Some('/') {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    i += 1;
                }
            }
        } else if c.is_alphanumeric() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let raw_prefix = matches!(word.as_str(), "r" | "br" | "cr");
            let hashes = chars[i..].iter().take_while(|c| **c == '#').count();
            if raw_prefix && at(i + hashes) == Some('"') {
                let (text, next) = raw(i);
                out.push(Token::Str(text));
                i = next;
            } else if matches!(word.as_str(), "b" | "c") && at(i) == Some('"') {
                let (text, next) = quoted(i);
                out.push(Token::Str(text));
                i = next;
            } else if word == "r" && hashes == 1 {
                // a raw identifier: r#type
                i += 1;
            } else {
                out.push(Token::Ident(word));
            }
        } else if c == '"' {
            let (text, next) = quoted(i);
            out.push(Token::Str(text));
            i = next;
        } else if c == '\'' && (at(i + 2) == Some('\'') || at(i + 1) == Some('\\')) {
            // a char literal ('"', '\n'); a lifetime is read as a quote and a name
            i += 1;
            while i < chars.len() && chars[i] != '\'' {
                i += if chars[i] == '\\' { 2 } else { 1 };
            }
            i += 1;
            out.push(Token::Char);
        } else {
            out.push(Token::Punct(c));
            i += 1;
        }
    }
    out
}

/// The folder names the viewer's code joins to its local data folder, or
/// puts beside its logs or media plugins: `data_local_dir().join("…")`,
/// `logs_dir().with_file_name("…")`, `media_plugins_dir().with_file_name("…")`,
/// or `logs_dir().parent()….join("…")` (`joined_to_the_parent`), whatever the
/// spaces, comments and form of the string literal. A path cut in two (a
/// variable for the parent) is not read.
fn data_folders_written(source: &str) -> std::collections::BTreeSet<String> {
    let tokens = tokens(source);
    let mut names = std::collections::BTreeSet::new();
    for (at, call) in tokens.windows(7).enumerate() {
        let [
            Token::Ident(base),
            Token::Punct('('),
            Token::Punct(')'),
            Token::Punct('.'),
            Token::Ident(method),
            Token::Punct('('),
            Token::Str(name),
        ] = call
        else {
            continue;
        };
        // the call closes after the name, a trailing comma allowed
        let closes = matches!(tokens.get(at + 7), Some(Token::Punct(')')))
            || matches!(tokens.get(at + 7..at + 9), Some([Token::Punct(','), Token::Punct(')')]));
        if !closes {
            continue;
        }
        let wanted = match base.as_str() {
            "data_local_dir" => "join",
            "logs_dir" | "media_plugins_dir" => "with_file_name",
            _ => continue,
        };
        if method == wanted {
            names.insert(name.clone());
        }
    }
    names.extend((0..tokens.len()).filter_map(|at| joined_to_the_parent(&tokens[at..])));
    names
}

/// The folder a call chain puts beside the logs or the media plugins through
/// their parent: `logs_dir().parent().unwrap_or(…).join("…")`, whatever
/// stands between the two calls (a `?`, methods with their arguments).
fn joined_to_the_parent(tokens: &[Token]) -> Option<String> {
    let punct = |at: usize, c: char| tokens.get(at) == Some(&Token::Punct(c));
    let ident = |at: usize| match tokens.get(at) {
        Some(Token::Ident(name)) => Some(name.as_str()),
        _ => None,
    };
    if !matches!(ident(0), Some("logs_dir" | "media_plugins_dir")) || !punct(1, '(') || !punct(2, ')') {
        return None;
    }
    let mut at = 3;
    let mut through_parent = false;
    loop {
        while punct(at, '?') {
            at += 1;
        }
        if !punct(at, '.') || !punct(at + 2, '(') {
            return None;
        }
        let method = ident(at + 1)?;
        let arguments = at + 3;
        // the parenthesis that closes the call
        let mut depth = 1;
        at = arguments;
        while depth > 0 {
            match tokens.get(at)? {
                Token::Punct('(') => depth += 1,
                Token::Punct(')') => depth -= 1,
                _ => {}
            }
            at += 1;
        }
        match (method, &tokens[arguments..at - 1]) {
            ("parent", []) if !through_parent => through_parent = true,
            // a second parent, or a folder joined to the logs themselves
            ("parent" | "join", _) if !through_parent => return None,
            ("parent", _) => return None,
            ("join", [Token::Str(name)] | [Token::Str(name), Token::Punct(',')]) => return Some(name.clone()),
            ("join", _) => return None,
            _ => {}
        }
    }
}

#[test]
fn the_source_scan_reads_split_calls_and_skips_comments_and_literals() {
    let source = r####"
        fn one() -> PathBuf {
            dirs.data_local_dir()
                .join("new-pack")
        }
        // dirs.data_local_dir().join("in-a-line-comment")
        /* dirs.data_local_dir().join("in-a-block-comment") /* nested */ */
        fn two() -> PathBuf {
            let quote = '"'; // a char literal does not open a string
            crate::logging::logs_dir()
                .with_file_name( "beside-the-logs" )
        }
        const TEXT: &str = "data_local_dir().join(\"in-a-string\") // not a comment";
        const RAW: &str = r#"data_local_dir().join("in-a-raw-string")"#;
        const RAW2: &str = r##"a "# inside, then data_local_dir().join("still-raw")"##;
        fn three<'a>(dir: &'a Path) -> PathBuf {
            crate::settings::media_plugins_dir().with_file_name("beside-the-plugins")
        }
        fn four(d: &Dirs) -> PathBuf {
            let bytes = br#"" /*"#; d.data_local_dir().join("after-a-byte-raw-string")
        }
        fn five(d: &Dirs) -> PathBuf {
            let c_text = cr##"" */ "##; d.data_local_dir().join(r"raw-argument")
        }
        fn six(d: &Dirs) -> PathBuf {
            d.data_local_dir().join(r#"hashed-raw-argument"#)
        }
        fn seven(d: &Dirs) -> (PathBuf, PathBuf) {
            (d.data_local_dir().join("trailing-comma",), d.data_local_dir().join(r#"raw-trailing-comma"#,))
        }
        fn eight(d: &Dirs) -> (PathBuf, PathBuf, PathBuf) {
            // a second argument, a char literal included, is not a folder name
            (d.data_local_dir().join("x", 'y'), d.data_local_dir().join(r#"x"#, '\n'), d.data_local_dir().join("x", b'y',))
        }
    "####;
    let names: Vec<String> = data_folders_written(source).into_iter().collect();
    assert_eq!(
        names,
        [
            "after-a-byte-raw-string",
            "beside-the-logs",
            "beside-the-plugins",
            "hashed-raw-argument",
            "new-pack",
            "raw-argument",
            "raw-trailing-comma",
            "trailing-comma",
        ]
    );
}

#[test]
fn the_source_scan_reads_a_folder_joined_to_the_parent() {
    let source = r####"
        fn one() -> PathBuf {
            crate::logging::logs_dir().parent().unwrap_or(Path::new(".")).join("behind-unwrap-or")
        }
        fn two() -> Option<PathBuf> {
            Some(media_plugins_dir()
                .parent()? // the data folder
                .join( r"behind-a-question-mark", ))
        }
        fn three() -> Option<PathBuf> {
            logs_dir().parent().map(|data| data.to_path_buf()).map(PathBuf::from)?.join("behind-two-maps")
        }
        // logs_dir().parent().unwrap().join("in-a-comment")
        const TEXT: &str = "logs_dir().parent().unwrap().join(\"in-a-string\")";
        fn four(name: &str) -> Option<PathBuf> {
            // inside the logs, two folders up, a name of its own, another chain
            logs_dir().join("inside").parent()?.join("back-inside");
            logs_dir().parent()?.parent()?.join("above");
            logs_dir().parent()?.join(name);
            logs_dir().parent()?; other.join("elsewhere");
            Some(logs_dir().parent()?.to_path_buf())
        }
    "####;
    let names: Vec<String> = data_folders_written(source).into_iter().collect();
    assert_eq!(names, ["behind-a-question-mark", "behind-two-maps", "behind-unwrap-or"]);
}

/// An empty folder of this test run.
fn scratch(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("aurora-uninstall-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("scratch folder");
    root
}

#[test]
fn the_users_own_folders_are_printed_after_the_list_to_delete() {
    let (own, users) = (PathBuf::from("support"), PathBuf::from("Documents"));
    let mut report = Report {
        steps: Vec::new(),
        blender: Vec::new(),
        remaining: vec![Remaining {
            kinds: vec![Kind::Settings],
            path: own.clone(),
        }],
        kept: vec![Kept {
            kinds: vec![Kind::Transcripts],
            path: users.clone(),
            own: vec![users.join("id/chat_logs")],
            shared: true,
            inside: false,
        }],
        dry_run: true,
    };
    let row = |kind: Kind, path: &Path| format!("  {}: {}", kind_label(kind), path.display());
    let text = printed(&report);
    let (delete, yours) = text.split_once(aurora_i18n::tr!("uninstall-kept-text")).expect("the second list");
    assert!(delete.contains(&row(Kind::Settings, &own)), "{delete}");
    assert!(!delete.contains(&row(Kind::Transcripts, &users)), "{delete}");
    assert!(yours.contains(&row(Kind::Transcripts, &users)), "{yours}");
    assert!(yours.contains(aurora_i18n::tr!("uninstall-kept-shared")), "{yours}");
    assert!(yours.contains(&users.join("id/chat_logs").display().to_string()), "{yours}");
    // nothing of the user's: no second list
    report.kept.clear();
    assert!(!printed(&report).contains(aurora_i18n::tr!("uninstall-kept")));
}

#[test]
fn a_chosen_chat_folder_is_never_offered_for_deletion_nor_hides_another_row() {
    // the chat history in a folder that holds one of Aurora's own (the home
    // folder, say): listed for deletion, it took that row's place
    let root = scratch("settings");
    let (photos, cache) = (root.join("photos"), root.join("big disk"));
    let own_cache = cache.join(crate::cache_location::ROOT_NAME);
    for dir in [&photos, &own_cache] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let mut settings = Settings {
        chat_log_location: root.to_string_lossy().into_owned(),
        log_legacy_layout: true,
        cache_location: cache.to_string_lossy().into_owned(),
        ..Default::default()
    };
    settings.snapshot.folder = Some(photos.clone());
    let (remaining, kept) = left(&settings, &[]);
    let own = remaining.iter().find(|r| r.path == own_cache).expect("Aurora's cache has its row");
    assert_eq!(own.kinds, [Kind::ChosenCache]);
    for users in [&root, &photos, &cache] {
        assert!(remaining.iter().all(|r| r.path != *users), "{} is not Aurora's", users.display());
    }
    let row = |path: &Path| kept.iter().find(|k| k.path == path).expect("a folder of the user's");
    assert_eq!(
        (row(&root).kinds.as_slice(), row(&root).shared),
        ([Kind::Transcripts].as_slice(), true)
    );
    assert_eq!(
        (row(&photos).kinds.as_slice(), row(&photos).shared),
        ([Kind::Photos].as_slice(), false)
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_folder_of_the_users_says_what_is_auroras_and_who_else_uses_it() {
    let root = scratch("kept");
    let id = "a2e76fcd-9360-4f6d-a924-000000000003";
    let (documents, viewer, settings) = (root.join("Documents"), root.join(".firestorm_x64"), root.join("settings"));
    let own = documents.join(id).join("chat_logs");
    for dir in [
        own.clone(),
        // not Aurora's: no chat history in it, or not an account id as
        // Aurora writes one
        documents.join("a2e76fcd-9360-4f6d-a924-000000000004"),
        documents.join("A2E76FCD-9360-4F6D-A924-000000000005/chat_logs"),
        documents.join("jane_resident/chat_logs"),
        viewer.join("jane_resident"),
        settings.join("photos/Aurora Viewer"),
    ] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let mut left = remaining(vec![(Kind::Settings, settings.clone())], Path::exists);
    let kept = kept(
        vec![
            (Kind::Transcripts, documents.clone(), false),
            (Kind::Transcripts, viewer.clone(), false),
            (Kind::Transcripts, root.join("gone"), true),
            (Kind::Photos, settings.join("photos/Aurora Viewer"), false),
            // the same folder, spelled another way
            (Kind::Films, documents.join("../Documents"), false),
        ],
        &mut left,
    );
    let told: Vec<_> = kept.iter().map(|k| (k.kinds.as_slice(), &k.path, k.shared, k.inside)).collect();
    assert_eq!(
        told,
        [
            ([Kind::Transcripts, Kind::Films].as_slice(), &documents, false, false),
            // another viewer's folder by its name, whatever the settings say
            ([Kind::Transcripts].as_slice(), &viewer, true, false),
            // no pictures folder on this system: the photos are in the
            // settings folder, which is to be deleted
            ([Kind::Photos].as_slice(), &settings.join("photos/Aurora Viewer"), false, true),
        ]
    );
    assert_eq!(kept[0].own, std::slice::from_ref(&own));
    assert!(kept[1].own.is_empty());
    let notes = |kept: &Kept| kept_notes(kept, |path| path.display().to_string());
    assert_eq!(notes(&kept[0]).len(), 1);
    assert!(notes(&kept[0])[0].contains(&own.display().to_string()));
    assert_eq!(notes(&kept[1]), [aurora_i18n::tr!("uninstall-kept-shared")]);
    assert_eq!(notes(&kept[2]), [aurora_i18n::tr!("uninstall-kept-inside")]);
    let _ = std::fs::remove_dir_all(&root);
}

/// The user can choose one of Aurora's own places, a folder that a file has
/// replaced since, and another viewer's folder through a link.
#[test]
fn a_chosen_folder_is_told_once_whatever_it_is() {
    let root = scratch("kept-odd");
    let (settings, logs, replaced) = (root.join("settings"), root.join("logs"), root.join("replaced"));
    let (photos, viewer) = (logs.join("photos"), root.join(".firestorm_x64"));
    let linked = root.join(".alchemy");
    for dir in [&settings, &photos, &viewer, &linked] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(&replaced, b"not a folder").unwrap();
    let mut left = remaining(vec![(Kind::Settings, settings.clone()), (Kind::Logs, logs.clone())], Path::exists);
    let mut folders = vec![
        (Kind::Transcripts, logs.clone(), false),
        (Kind::Photos, photos.clone(), false),
        (Kind::Films, replaced, false),
    ];
    #[cfg(unix)]
    {
        // a folder chosen through a link alone, and one chosen through a
        // link, then by its own name: both are another viewer's
        std::os::unix::fs::symlink(&linked, root.join("Old chat")).unwrap();
        std::os::unix::fs::symlink(&viewer, root.join("Chat")).unwrap();
        folders.push((Kind::Transcripts, root.join("Old chat"), false));
        folders.push((Kind::Transcripts, root.join("Chat"), false));
    }
    folders.push((Kind::Transcripts, viewer.clone(), false));
    let kept = kept(folders, &mut left);
    // the logs are the user's choice now: no longer to delete, still named
    // with what Aurora keeps there
    assert_eq!(left.iter().map(|place| &place.path).collect::<Vec<_>>(), [&settings]);
    let mut expected = vec![
        (vec![Kind::Transcripts, Kind::Logs], logs, false, false),
        (vec![Kind::Photos], photos, false, false),
    ];
    // each by the name it was first chosen by
    if cfg!(unix) {
        expected.push((vec![Kind::Transcripts], root.join("Old chat"), true, false));
        expected.push((vec![Kind::Transcripts], root.join("Chat"), true, false));
    } else {
        expected.push((vec![Kind::Transcripts], viewer, true, false));
    }
    let told: Vec<_> = kept.into_iter().map(|k| (k.kinds, k.path, k.shared, k.inside)).collect();
    assert_eq!(told, expected);
    let _ = std::fs::remove_dir_all(&root);
}

/// The marker of the last run's cache says where it was, not whose the folder
/// is now: it is named, with what to do of it, and never offered whole.
#[test]
fn the_last_runs_cache_is_named_but_never_offered_for_deletion() {
    let root = scratch("old-cache");
    let name = crate::cache_location::ROOT_NAME;
    let (current, old) = (root.join("new disk").join(name), root.join("old disk").join(name));
    for dir in [&current, &old] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(old.join("thesis.odt"), b"the user's by now").unwrap();
    let settings = Settings::default();
    let (remaining, kept) = left_with(&settings, &[], (vec![current.clone()], Some(old.clone())));
    assert!(remaining.iter().any(|place| place.path == current), "the cache in use is Aurora's");
    assert!(remaining.iter().all(|place| !old.starts_with(&place.path)), "{remaining:?}");
    let row = kept.iter().find(|kept| kept.path == old).expect("the old cache has its row");
    assert_eq!(row.kinds, [Kind::ChosenCache]);
    assert_eq!(
        kept_notes(row, |path| path.display().to_string()),
        [aurora_i18n::tr!("uninstall-kept-cache")]
    );
    // the cache in use, spelled another way: still that one place to delete
    let around = root.join("new disk/../new disk").join(name);
    let (remaining, kept) = left_with(&settings, &[], (vec![current.clone()], Some(around)));
    assert!(remaining.iter().any(|place| place.path == current));
    assert!(kept.iter().all(|kept| !kept.kinds.contains(&Kind::ChosenCache)));
    let _ = std::fs::remove_dir_all(&root);
}

/// One of Aurora's places chosen by the user is not to be deleted: what
/// Aurora keeps apart inside it is, and keeps its own row.
#[test]
fn auroras_places_in_a_chosen_one_keep_their_rows() {
    let root = scratch("nested");
    let (settings, elsewhere) = (root.join("settings"), root.join("elsewhere"));
    let (cache, logs) = (settings.join(crate::cache_location::ROOT_NAME), settings.join("logs"));
    let deep = logs.join("instances");
    for dir in [&cache, &deep, &elsewhere] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let candidates = vec![
        (Kind::Settings, settings.clone()),
        (Kind::ChosenCache, cache.clone()),
        (Kind::Logs, logs.clone()),
        (Kind::Instances, deep),
        (Kind::MediaPlugins, elsewhere.clone()),
    ];
    let row = |kinds: &[Kind], path: &Path| Remaining {
        kinds: kinds.to_vec(),
        path: path.to_path_buf(),
    };
    // nothing chosen: the settings folder stands for all it holds
    let (remaining, kept) = places(candidates.clone(), Vec::new());
    assert_eq!(
        remaining,
        [
            row(&[Kind::Settings, Kind::ChosenCache, Kind::Logs, Kind::Instances], &settings),
            row(&[Kind::MediaPlugins], &elsewhere),
        ]
    );
    assert!(kept.is_empty());
    // chosen for the chat history, it is kept: the places in it have rows
    let (remaining, kept) = places(candidates, vec![(Kind::Transcripts, settings.clone(), false)]);
    assert_eq!(
        remaining,
        [
            row(&[Kind::ChosenCache], &cache),
            row(&[Kind::Logs, Kind::Instances], &logs),
            row(&[Kind::MediaPlugins], &elsewhere),
        ]
    );
    assert_eq!(kept.len(), 1);
    assert_eq!(
        (kept[0].kinds.as_slice(), &kept[0].path),
        ([Kind::Transcripts, Kind::Settings].as_slice(), &settings)
    );
    assert!(!kept[0].inside);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_dlss_folder_other_than_the_default_is_never_listed() {
    let root = std::env::temp_dir().join(format!("aurora-uninstall-dlss-{}", std::process::id()));
    let custom = root.join("home");
    std::fs::create_dir_all(&custom).expect("custom folder");
    std::fs::write(custom.join("thesis.odt"), b"not the viewer's").expect("unrelated file");
    let default = root.join("data/aurora-dlss");
    // AURORA_DLSS_DIR names another folder of the user's: nothing to delete there
    assert_eq!(dlss_listed(Some(custom.clone()), Some(default.clone())), None);
    assert_eq!(dlss_listed(Some(PathBuf::from("/")), Some(default.clone())), None);
    // the folder the viewer made, while DLSS uses it: with no
    // AURORA_DLSS_DIR, or one that names that same folder
    assert_eq!(dlss_listed(Some(default.clone()), Some(default.clone())), Some(default.clone()));
    let same = root.join("data/./aurora-dlss/");
    assert_eq!(dlss_listed(Some(same), Some(default.clone())), Some(default.clone()));
    // spelled another way, through `..`: the same folder once it exists
    let around = default.join("../aurora-dlss");
    assert_eq!(dlss_listed(Some(around.clone()), Some(default.clone())), None);
    std::fs::create_dir_all(&default).unwrap();
    assert_eq!(dlss_listed(Some(around), Some(default.clone())), Some(default.clone()));
    // an existing folder beside it is still another one
    let beside = root.join("data/other");
    std::fs::create_dir_all(&beside).unwrap();
    assert_eq!(dlss_listed(Some(beside), Some(default.clone())), None);
    // a link to it, and Windows' verbatim spelling: the same folder, and
    // the default path is what is listed
    #[cfg(unix)]
    {
        let link = root.join("dlss-link");
        std::os::unix::fs::symlink(&default, &link).unwrap();
        assert_eq!(dlss_listed(Some(link), Some(default.clone())), Some(default.clone()));
    }
    #[cfg(windows)]
    {
        // (a verbatim path takes no `/`: the components joined again)
        let plain: PathBuf = default.components().collect();
        let verbatim = PathBuf::from(format!(r"\\?\{}", plain.display()));
        assert_eq!(dlss_listed(Some(verbatim), Some(default.clone())), Some(default.clone()));
    }
    // a build without DLSS
    assert_eq!(dlss_listed(None, None), None);
    // and the custom folder cannot swallow the other entries
    let candidates: Vec<(Kind, PathBuf)> = [(Kind::Logs, custom.join("logs")), (Kind::Settings, root.join("config"))]
        .into_iter()
        .chain(dlss_listed(Some(root.clone()), Some(default)).map(|dir| (Kind::Dlss, dir)))
        .collect();
    let left = remaining(candidates, |_| true);
    assert_eq!(left.len(), 2);
    assert!(left.iter().all(|r| r.path != root && !r.kinds.contains(&Kind::Dlss)));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn every_folder_the_viewer_writes_in_its_data_folder_is_listed() {
    // #5832: the ffmpeg pack, the LiveMesh secrets and the viewers' status
    // files were left behind unlisted. Every folder the sources join to the
    // local data folder, or put beside the logs or the media plugins, has a
    // row here naming the helper its writer uses, and the list holds that
    // exact path: a folder added in the sources fails until it is listed.
    fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("source folder").flatten() {
            let path = entry.path();
            if path.is_dir() {
                sources(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }
    let mut files = Vec::new();
    sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    // neither these tests nor the list itself: a folder is known by its writer
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let ours = [source.join("uninstall/tests.rs"), source.join("uninstall.rs")];
    let mut written = std::collections::BTreeSet::new();
    for file in files.iter().filter(|f| !ours.contains(f)) {
        written.extend(data_folders_written(&std::fs::read_to_string(file).expect("source")));
    }
    let writers: [(&str, Kind, Option<PathBuf>); 6] = [
        ("logs", Kind::Logs, Some(crate::logging::logs_dir())),
        ("instances", Kind::Instances, Some(crate::instances::folder())),
        ("media-plugins", Kind::MediaPlugins, Some(crate::settings::media_plugins_dir())),
        ("ffmpeg", Kind::FfmpegPack, Some(crate::director_ffmpeg::pack_root())),
        ("blender-live", Kind::BlenderLive, crate::blender_live::token_folder()),
        // its writer, `bug_report::files`, is out of the build (main.rs)
        (
            "bug-reports",
            Kind::BugReports,
            Some(crate::logging::logs_dir().with_file_name("bug-reports")),
        ),
    ];
    let named: std::collections::BTreeSet<String> = writers.iter().map(|(name, ..)| (*name).to_owned()).collect();
    assert_eq!(
        written, named,
        "a folder the viewer writes needs its row here and its place in folder_candidates"
    );
    let listed = folder_candidates(&[], &[]);
    for (name, kind, path) in writers {
        let path = path.expect("the user's data folder");
        assert_eq!(path.file_name().and_then(|n| n.to_str()), Some(name));
        assert!(
            listed.contains(&(kind, path.clone())),
            "{name}: {} not listed as {kind:?}",
            path.display()
        );
    }
    // the DLSS folder: the default one of a DLSS build, while DLSS uses it
    // (no AURORA_DLSS_DIR, or one naming that same folder); never in a
    // build without DLSS
    let dlss: Vec<&PathBuf> = listed
        .iter()
        .filter(|(kind, _)| *kind == Kind::Dlss)
        .map(|(_, path)| path)
        .collect();
    let dlss_build = cfg!(all(
        feature = "dlss",
        any(target_os = "linux", all(windows, target_arch = "x86_64"))
    ));
    let data = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").filter(|d| !d.is_empty()).map(PathBuf::from)
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .filter(|d| !d.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
    };
    let default = data.map(|data| data.join("aurora-dlss"));
    let in_use = std::env::var_os("AURORA_DLSS_DIR")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| default.clone());
    // the same folder however AURORA_DLSS_DIR spells it (`dlss_listed`)
    match dlss_listed(in_use, default).filter(|_| dlss_build) {
        Some(default) => assert_eq!(dlss, [&default]),
        None => assert!(dlss.is_empty(), "{dlss:?}"),
    }
}

#[test]
fn run_does_not_hold_the_history_vault_lock_around_deletion() {
    // Regression: run() must not take the vault lock itself, because the
    // real system impl takes it around key deletion (a non-reentrant lock
    // would deadlock / time out).
    struct Locking;
    impl System for Locking {
        fn links(&self) -> Vec<String> {
            vec![]
        }
        fn remove_links(&mut self) -> Result<(), String> {
            Ok(())
        }
        fn notification_id(&self) -> Option<String> {
            None
        }
        fn remove_notification_id(&mut self) -> Result<(), String> {
            Ok(())
        }
        fn delete_secret(&mut self, service: &str, account: &str) -> Result<bool, String> {
            if (service, account) == crate::ui::scripts::HISTORY_STORE_ENTRY {
                let _lock = crate::ui::scripts::history_vault_lock().map_err(|e| e.to_string())?;
            }
            Ok(true)
        }
        fn remove_blender_addon(&mut self) -> Vec<AddonRemoval> {
            vec![]
        }
    }
    let plan = Plan {
        parts: vec![Part::Secret(Secret::ScriptHistoryKey)],
    };
    let (steps, _) = run(&plan, &mut Locking);
    assert!(matches!(
        steps.as_slice(),
        [(Part::Secret(Secret::ScriptHistoryKey), Done::Removed)]
    ));
}
