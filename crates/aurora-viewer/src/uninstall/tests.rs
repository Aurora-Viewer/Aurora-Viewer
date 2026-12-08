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
            &Done::Removed,
            // never saved: the cache key, the crash reports' and the
            // proxy's credentials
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

/// Rust source with its comments taken out and the spaces outside string
/// literals dropped, so that a call split over lines reads as one and a
/// call in a comment is not read at all.
fn code_only(source: &str) -> String {
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::with_capacity(source.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c == '/' && next == Some('/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && next == Some('*') {
            // block comments nest in Rust
            let mut depth = 0;
            while i < chars.len() {
                if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                    depth += 1;
                    i += 2;
                } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    i += 1;
                }
            }
        } else if c == 'r'
            && (next == Some('"') || next == Some('#'))
            && !chars.get(i.wrapping_sub(1)).is_some_and(|p| p.is_alphanumeric() || *p == '_')
        {
            // a raw string: r"…", r#"…"#
            let hashes = chars[i + 1..].iter().take_while(|c| **c == '#').count();
            if chars.get(i + 1 + hashes) != Some(&'"') {
                out.push(c);
                i += 1;
                continue;
            }
            let start = i;
            i += 2 + hashes;
            while i < chars.len() && !(chars[i] == '"' && chars[i + 1..].iter().take(hashes).filter(|c| **c == '#').count() == hashes) {
                i += 1;
            }
            i = (i + 1 + hashes).min(chars.len());
            out.extend(&chars[start..i]);
        } else if c == '"' {
            let start = i;
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                i += if chars[i] == '\\' { 2 } else { 1 };
            }
            i = (i + 1).min(chars.len());
            out.extend(&chars[start..i]);
        } else if c == '\'' && (chars.get(i + 2) == Some(&'\'') || next == Some('\\')) {
            // a char literal ('"', '\n'), not a lifetime
            let start = i;
            i += 1;
            while i < chars.len() && chars[i] != '\'' {
                i += if chars[i] == '\\' { 2 } else { 1 };
            }
            i = (i + 1).min(chars.len());
            out.extend(&chars[start..i]);
        } else {
            if !c.is_whitespace() {
                out.push(c);
            }
            i += 1;
        }
    }
    out
}

/// The folder names the viewer's code joins to its local data folder, or
/// puts beside its logs or media plugins.
fn data_folders_written(source: &str) -> std::collections::BTreeSet<String> {
    let code = code_only(source);
    let mut names = std::collections::BTreeSet::new();
    for pattern in [
        "data_local_dir().join(\"",
        "logs_dir().with_file_name(\"",
        "media_plugins_dir().with_file_name(\"",
    ] {
        for (at, _) in code.match_indices(pattern) {
            let rest = &code[at + pattern.len()..];
            if let Some(end) = rest.find('"') {
                names.insert(rest[..end].to_owned());
            }
        }
    }
    names
}

#[test]
fn the_source_scan_reads_split_calls_and_skips_comments() {
    let source = r#"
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
        fn three<'a>(dir: &'a Path) -> PathBuf {
            crate::settings::media_plugins_dir().with_file_name("beside-the-plugins")
        }
    "#;
    let names: Vec<String> = data_folders_written(source).into_iter().collect();
    // (a string literal keeps its text as written: its escaped quotes are
    // no call, and its "//" no comment)
    assert_eq!(names, ["beside-the-logs", "beside-the-plugins", "new-pack"]);
}

#[test]
fn a_dlss_folder_the_user_chose_is_never_listed() {
    let root = std::env::temp_dir().join(format!("aurora-uninstall-dlss-{}", std::process::id()));
    let custom = root.join("home");
    std::fs::create_dir_all(&custom).expect("custom folder");
    std::fs::write(custom.join("thesis.odt"), b"not the viewer's").expect("unrelated file");
    let default = root.join("data/aurora-dlss");
    // AURORA_DLSS_DIR names the user's own folder: nothing to delete there
    assert_eq!(dlss_listed(Some(custom.clone()), Some(default.clone())), None);
    assert_eq!(dlss_listed(Some(PathBuf::from("/")), Some(default.clone())), None);
    // the folder the viewer made, while DLSS uses it
    assert_eq!(dlss_listed(Some(default.clone()), Some(default.clone())), Some(default.clone()));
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
    let this_file = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/uninstall/tests.rs");
    let mut written = std::collections::BTreeSet::new();
    for file in files.iter().filter(|f| **f != this_file) {
        written.extend(data_folders_written(&std::fs::read_to_string(file).expect("source")));
    }
    let writers: [(&str, Kind, Option<PathBuf>); 5] = [
        ("logs", Kind::Logs, Some(crate::logging::logs_dir())),
        ("instances", Kind::Instances, Some(crate::instances::folder())),
        ("media-plugins", Kind::MediaPlugins, Some(crate::settings::media_plugins_dir())),
        ("ffmpeg", Kind::FfmpegPack, Some(crate::director_ffmpeg::pack_root())),
        ("blender-live", Kind::BlenderLive, crate::blender_live::token_folder()),
    ];
    let named: std::collections::BTreeSet<String> = writers.iter().map(|(name, ..)| (*name).to_owned()).collect();
    assert_eq!(
        written, named,
        "a folder the viewer writes needs its row here and its place in folder_candidates"
    );
    let listed = folder_candidates(&[], &[], &[]);
    for (name, kind, path) in writers {
        let path = path.expect("the user's data folder");
        assert_eq!(path.file_name().and_then(|n| n.to_str()), Some(name));
        assert!(
            listed.contains(&(kind, path.clone())),
            "{name}: {} not listed as {kind:?}",
            path.display()
        );
    }
    // the DLSS folder: the default one of a DLSS build, unless
    // AURORA_DLSS_DIR names another; never in a build without DLSS
    let dlss: Vec<&PathBuf> = listed
        .iter()
        .filter(|(kind, _)| *kind == Kind::Dlss)
        .map(|(_, path)| path)
        .collect();
    let dlss_build = cfg!(all(
        feature = "dlss",
        any(target_os = "linux", all(windows, target_arch = "x86_64"))
    ));
    let custom = std::env::var_os("AURORA_DLSS_DIR").is_some_and(|d| !d.is_empty());
    if dlss_build && !custom {
        let data = if cfg!(windows) {
            std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
        } else {
            std::env::var_os("XDG_DATA_HOME")
                .filter(|d| !d.is_empty())
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        };
        assert_eq!(dlss, [&data.expect("the user's data folder").join("aurora-dlss")]);
    } else {
        assert!(dlss.is_empty(), "{dlss:?}");
    }
}
