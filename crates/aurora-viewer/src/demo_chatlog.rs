//! AURORA_DEMO_CHATLOG: the conversation transcripts without a grid. The
//! demo is its own "grid" (`chat_log::grid_name`), so its files live in the
//! demo account's own folder, under the demo settings; this scenario writes
//! there the transcripts it shows, the same at every run.
//!
//! - `im`: a conversation with history from two earlier days, greyed, then
//!   a new message;
//! - `find`: the same, then Ctrl+F (pointer over the window) and a word
//!   typed at frame 300: the find field and its matches (`find:none` a word
//!   that is not there, `:legacy` the Legacy style, `:narrow` the rail);
//! - `history`: the History window on a transcript of 20 000 messages
//!   (`history:find`: Ctrl+F and a word typed at frame 300, searched in the
//!   whole file);
//! - `offline`: the instant messages kept while we were away, as the
//!   request made at login returns them;
//! - `service`: the Chat Service's history of the direct conversations,
//!   served by the demo (`service_reply`): `offline`'s messages, then
//!   Nova's history of more than one page, which covers the transcript
//!   and the offline messages (each line shows once), Orion's without an
//!   open conversation (listed in the conversation log) and Tess's; the
//!   service's folder starts empty at each run; `service:refine` simulates
//!   a slow login and a later quick clock reading (#6215);
//! - `restore`: saved private and group conversations, reopened without
//!   an incoming message, including the old untyped file format; `restore:slow`
//!   holds the mute reply until frame 1100 to check immediate display;
//!   `restore:echo` then gives the reopened group chat one message both as
//!   IM_SESSION_SEND and in an invitation (#6319), then a sentence sent twice;
//!   `restore:senders` gives the reopened group chat a history written by a
//!   member whose name is not cached, who speaks at frame 900 (#6539);
//!   `restore:senders:history` opens its History window too, and `:alone`
//!   after it closes the conversation;
//! - `import`: the import window of Preferences › Chat over a synthetic
//!   Legacy Viewer folder (`import:run` imports and shows the merged
//!   History, `import:again` imports twice, `import:login` as the import at
//!   login does, `import:same` with the folder Aurora writes to, `import:none`
//!   with no Legacy Viewer found);
//! - `shared`: a synthetic Legacy Viewer folder picked as the transcripts'
//!   folder, for the run only: Preferences › Chat › History asks whether to
//!   share it (`shared:on` answers Share at once, so Nova's conversation
//!   shows the Legacy Viewer's lines before the new message; `shared:on:log`
//!   opens the Conversation Log window too);
//! - `long:<n>`: a conversation of `n` lines, nothing written (to measure
//!   the cost of the conversation view); `long:<n>:scroll` scrolls it up
//!   with the wheel from frame 320 to 380, through lines never laid out.

use crate::world::chat_log::{conversations, format, names, store};
use aurora_net::{InstantMessage, NetEvent};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};
use uuid::Uuid;

/// The resident of the scenario's conversation ("Nova" for the demo's name
/// service).
pub const PEER: Uuid = Uuid::from_u128(0xA0E0_A6E1_0000_0000_0000_0000_0000_0020);
/// A second resident of the synthetic Legacy Viewer's `conversation.log`
/// (`shared`), listed in the Conversation Log window beside Nova.
const LEGACY_PEER: Uuid = Uuid::from_u128(0xA0E0_A6E1_0000_0000_0000_0000_0000_0021);

/// Messages of the History window's transcript.
const LONG_MESSAGES: u64 = 19_949;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Im,
    Find,
    History {
        find: bool,
    },
    Offline,
    Service,
    Restore,
    Import(ImportStage),
    /// The Legacy layout: a synthetic Legacy Viewer folder picked for the
    /// session only, which asks whether to share it; `on`, Share answered
    /// at once; `log`, the Conversation Log window opened too.
    Shared {
        on: bool,
        log: bool,
    },
    Long {
        lines: usize,
        scroll: bool,
    },
}

/// What `import` goes through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportStage {
    Window,
    Run,
    Again,
    Login,
    Same,
    None,
}

pub fn mode() -> Option<Mode> {
    let v = std::env::var("AURORA_DEMO_CHATLOG").ok()?;
    let (mode, arg) = v.split_once(':').unwrap_or((v.as_str(), ""));
    Some(match mode {
        "find" => Mode::Find,
        "history" => Mode::History { find: arg == "find" },
        "offline" => Mode::Offline,
        "service" => Mode::Service,
        "shared" => Mode::Shared {
            on: arg.split(':').any(|part| part == "on"),
            log: arg.split(':').any(|part| part == "log"),
        },
        // `restore:slow`, `:echo` and `:senders` are the same scenario, timed
        "restore" => Mode::Restore,
        "import" => Mode::Import(match arg {
            "run" => ImportStage::Run,
            "again" => ImportStage::Again,
            "login" => ImportStage::Login,
            "same" => ImportStage::Same,
            "none" => ImportStage::None,
            _ => ImportStage::Window,
        }),
        "long" => {
            let (lines, scroll) = arg.split_once(':').unwrap_or((arg, ""));
            Mode::Long {
                lines: lines.parse().unwrap_or(2000),
                scroll: scroll == "scroll",
            }
        }
        _ => Mode::Im,
    })
}

/// How far `service:skew`'s grid clock is ahead of the computer's: the
/// reporter's computer of #4233 was 133 s behind the grid.
pub const SKEW_SECS: i64 = 133;

/// `service:skew`: the demo grid's clock ahead of the computer's, and a
/// live IM the service keeps too.
pub fn service_skew() -> bool {
    std::env::var("AURORA_DEMO_CHATLOG").is_ok_and(|value| value == "service:skew")
}

/// `service:refine`: a slow login initially stamps the live IM 8 s early.
pub fn service_refine() -> bool {
    std::env::var("AURORA_DEMO_CHATLOG").is_ok_and(|value| value == "service:refine")
}

static REFINE_AT: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);

/// Supply a synthetic, quick HTTP Date after the live IM and its history
/// copy have had time to reach the conversation. No network is involved.
pub fn poll_service_clock() {
    if !service_refine() {
        return;
    }
    let ready = if let Ok(mut at) = REFINE_AT.lock() {
        if at.is_some_and(|deadline| Instant::now() >= deadline) {
            at.take().is_some()
        } else {
            false
        }
    } else {
        false
    };
    if ready {
        let now = SystemTime::now();
        let date = chrono::DateTime::<chrono::Utc>::from(now)
            .format("%a, %d %b %Y %H:%M:%S GMT")
            .to_string();
        crate::ui::bars::clock::grid_reply_date(&aurora_net::caps::GridDate {
            date: &date,
            sent: now,
            received: now,
            round_trip: Duration::ZERO,
            source: aurora_net::caps::GridReply::ChatService,
        });
    }
}

/// `service:self` (#4499): `service` whose conversation list also holds a
/// direct conversation with the demo account itself, as the grid listed
/// for one account.
fn service_self() -> bool {
    std::env::var("AURORA_DEMO_CHATLOG").is_ok_and(|value| value == "service:self")
}

/// When the clock scenario's live IM was received, on the grid's clock,
/// in seconds: the service's copy of it.
static LIVE_RECEIVED: std::sync::Mutex<Option<u64>> = std::sync::Mutex::new(None);

/// The clock scenario's live IM, its service copy stamped on the grid's
/// clock when it is sent, as the grid records it.
pub fn service_live_message(agent: Uuid) -> NetEvent {
    let skew = if service_skew() { SKEW_SECS } else { 0 };
    let grid = crate::ui::bars::clock::now_unix().saturating_add(skew);
    if service_refine()
        && let Ok(mut at) = REFINE_AT.lock()
    {
        *at = Some(Instant::now() + Duration::from_secs(30));
    }
    if let Ok(mut live) = LIVE_RECEIVED.lock() {
        *live = Some(u64::try_from(grid).unwrap_or(0));
    }
    new_message(agent)
}

/// `service:recvim` (#5246): `service` under RLVa's `@recvim=n`. Nova sends
/// an IM before the restriction, then a burst the viewer masks, and the
/// demo service keeps them as the grid does: their real text, and our busy
/// reply (dialog 20) to each masked one.
pub fn service_recvim() -> bool {
    std::env::var("AURORA_DEMO_CHATLOG").is_ok_and(|value| value == "service:recvim")
}

/// A live row the demo service keeps: grid seconds, sender, name, body,
/// dialog.
type LiveRow = (u64, Uuid, String, String, i32);

/// `service:recvim`'s live traffic with Nova, oldest first.
static LIVE_ROWS: std::sync::Mutex<Vec<LiveRow>> = std::sync::Mutex::new(Vec::new());

fn keep_live_row(from: Uuid, name: String, text: String, dialog: i32) {
    let now = u64::try_from(crate::ui::bars::clock::now_unix()).unwrap_or(0);
    if let Ok(mut rows) = LIVE_ROWS.lock() {
        rows.push((now, from, name, text, dialog));
    }
}

/// A live IM of Nova's, kept by the demo service with its real text when
/// it is sent.
fn live_message(agent: Uuid, text: &str) -> NetEvent {
    keep_live_row(PEER, peer_name(), text.to_owned(), 0);
    im(agent, text, false, 0)
}

/// `service:recvim`: Nova's IM before the restriction, shown as sent.
pub fn recvim_before(agent: Uuid) -> NetEvent {
    if let Ok(mut start) = RECVIM_START.lock() {
        *start = Some(std::time::Instant::now());
    }
    live_message(agent, sentences()[1])
}

/// When `service:recvim`'s first IM was sent; the burst follows it.
static RECVIM_START: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
/// The burst's IMs sent so far.
static RECVIM_SENT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// `service:recvim`'s burst under `@recvim=n`, one IM at a time when it is
/// due: three IMs 2 s apart, 8 s after the first one, as the grid test of
/// #5246 sent them (the last one showed while the earlier IM took the first
/// mask).
pub fn recvim_burst(agent: Uuid) -> Option<NetEvent> {
    use std::sync::atomic::Ordering;
    let start = (*RECVIM_START.lock().ok()?)?;
    let sent = RECVIM_SENT.load(Ordering::Relaxed);
    let s = sentences();
    let text = [s[2], s[3], s[4]].get(sent).copied()?;
    if start.elapsed() < Duration::from_secs(8 + 2 * sent as u64) {
        return None;
    }
    RECVIM_SENT.store(sent + 1, Ordering::Relaxed);
    Some(live_message(agent, text))
}

/// `service:recvim`: an IM we send Nova is kept by the demo service too,
/// the RLVa busy reply (dialog 20) included, as the grid keeps it.
pub fn keep_sent(command: &aurora_net::NetCommand) {
    if !service_recvim() {
        return;
    }
    if let aurora_net::NetCommand::SendImDialog {
        to: PEER,
        dialog: dialog @ (0 | 20),
        message,
        ..
    } = command
    {
        keep_live_row(super::DEMO_AGENT, "Aurora Demo".to_owned(), message.clone(), i32::from(*dialog));
    }
}

static DELAYED_MUTES: std::sync::Mutex<Option<NetEvent>> = std::sync::Mutex::new(None);

fn slow_restore() -> bool {
    std::env::var("AURORA_DEMO_CHATLOG").is_ok_and(|value| value == "restore:slow")
}

pub fn mute_list_reply(text: String) -> Vec<NetEvent> {
    let event = NetEvent::MuteList(aurora_net::MuteListSource::File(text));
    if slow_restore() {
        if let Ok(mut held) = DELAYED_MUTES.lock() {
            *held = Some(event);
        }
        Vec::new()
    } else {
        vec![event]
    }
}

pub fn delayed_mute_list(frame: u64) -> Option<NetEvent> {
    if frame < 1100 || !slow_restore() {
        return None;
    }
    DELAYED_MUTES.lock().ok()?.take()
}

/// `restore:echo` (#6319): `restore`, then the reopened group chat gets
/// Nova's message both as IM_SESSION_SEND and, half a second later, in a
/// ChatterBoxInvitation, as the grid sent it to a chat rejoined at login;
/// then Nova sends one sentence twice, both shown.
pub fn restore_echo() -> bool {
    std::env::var("AURORA_DEMO_CHATLOG").is_ok_and(|value| value == "restore:echo")
}

/// `restore:senders` (#6539): the reopened group chat has a history written
/// by a member the name cache does not know, until they speak.
pub fn restore_senders() -> bool {
    std::env::var("AURORA_DEMO_CHATLOG")
        .is_ok_and(|value| value == "restore:senders" || value == "restore:senders:history" || value == "restore:senders:history:alone")
}

/// `restore:senders:history:alone`: the History window without the
/// conversation, and the member's name comes without a word of theirs:
/// nothing but that window draws them, so their picture is there only if it
/// asked for it.
pub fn restore_senders_alone() -> bool {
    std::env::var("AURORA_DEMO_CHATLOG").is_ok_and(|value| value == "restore:senders:history:alone")
}

/// `restore:senders:history`: whether to open the group's History window as
/// well. True once.
pub fn restore_senders_history_due() -> bool {
    static OPENED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    std::env::var("AURORA_DEMO_CHATLOG").is_ok_and(|value| value == "restore:senders:history" || value == "restore:senders:history:alone")
        && !OPENED.swap(true, std::sync::atomic::Ordering::Relaxed)
}

/// The group member of `restore:senders`, seen nowhere else in the demo: no
/// lookup caches their name before they speak.
const WREN: Uuid = Uuid::from_u128(0xA0E0_A6E1_0000_0000_0000_0000_0000_6539);

/// The name service's answer for `restore:senders`' member: first, last and
/// display name.
pub fn sender_name(id: &Uuid) -> Option<(&'static str, &'static str, &'static str)> {
    (restore_senders() && *id == WREN).then_some(("Wren", "Field", "Wren"))
}

/// Their picture, for the history lines that find their sender.
pub fn has_sender_picture(id: &Uuid) -> bool {
    restore_senders() && *id == WREN
}

/// Write `restore:senders`' group transcript: the member's lines as Aurora
/// writes them, with their display name and username, one of ours, and one
/// of a resident whose name never comes. Only in the demo account's own
/// folder: a transcript anywhere else (a folder picked in Preferences, a
/// folder shared with Firestorm or the Second Life viewer) is never written over.
pub fn seed_restore_senders(dir: &Path, agent: Uuid, own_name: &str) -> std::io::Result<()> {
    if !restore_senders() {
        return Ok(());
    }
    if !is_own_demo_folder(dir, &demo_transcripts_dir(&crate::settings::accounts_dir(), agent)) {
        return Err(std::io::Error::other("not the demo account's own folder"));
    }
    std::fs::create_dir_all(dir)?;
    let stem = names::group(aurora_i18n::tr!("demo-northern-wolves"));
    let path = names::file_path(dir, &stem, None).ok_or_else(|| std::io::Error::other("no file name"))?;
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(scenario_now());
    let day = Duration::from_secs(86_400);
    let s = sentences();
    let mut text = String::new();
    for (minutes, from, line) in [
        (30, "Wren (wren.field)", s[0]),
        (28, own_name, s[1]),
        (26, "Ash Meadow", s[2]),
        (24, "Wren (wren.field)", s[4]),
    ] {
        let stamp = format::stamp(now - day - Duration::from_secs(60 * minutes), true);
        text.push_str(&format::format_line(Some(&stamp), from, line).replace('\n', store::EOL));
        text.push_str(store::EOL);
    }
    write_new(&path, &text)?;
    let _ = SENDERS_SEEDED.set(dir.to_path_buf());
    Ok(())
}

/// The folder `restore:senders`' transcript was written in, in this run.
static SENDERS_SEEDED: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Write a transcript that is not there yet: one `clear_restore_group` could
/// not remove is kept as it is, and this fails. A file only partly written
/// is removed.
fn write_new(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    let written = file.write_all(text.as_bytes());
    drop(file);
    if written.is_err() {
        let _ = std::fs::remove_file(path);
    }
    written
}

/// Whether the history was written (`seeded`) and the transcripts still go
/// into its folder.
fn history_is_in(seeded: Option<&Path>, dir: Option<&Path>) -> bool {
    seeded.is_some() && seeded == dir
}

/// Whether `restore:senders`' member has spoken.
static SENDER_SPOKE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `restore:senders`: the member speaks once, from frame 900. The view then
/// looks their name up, as on a grid, and the history lines they wrote get
/// their picture and their profile. Never without that history
/// (`seed_restore_senders`) in `dir`, the transcripts' folder now: their line
/// would only go into a transcript that was kept, or into another folder's,
/// one picked since the start included. With `alone`, only their name comes
/// (`restore_senders_alone`).
pub fn restore_senders_event(frame: u64, agent: Uuid, dir: Option<&Path>) -> Option<NetEvent> {
    senders_event(frame, agent, SENDERS_SEEDED.get().map(PathBuf::as_path), dir, &SENDER_SPOKE)
}

/// `restore_senders_event` for the history written in `seeded`; `spoke`:
/// whether the member has spoken.
fn senders_event(
    frame: u64,
    agent: Uuid,
    seeded: Option<&Path>,
    dir: Option<&Path>,
    spoke: &std::sync::atomic::AtomicBool,
) -> Option<NetEvent> {
    if frame < 900 || !history_is_in(seeded, dir) {
        return None;
    }
    if spoke.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    if restore_senders_alone() {
        return Some(NetEvent::Names(vec![(WREN, "Wren".to_owned(), "Field".to_owned())]));
    }
    Some(NetEvent::InstantMessage(InstantMessage {
        from_agent_id: WREN,
        from_name: "Wren Field".to_owned(),
        to_agent_id: agent,
        dialog: crate::world::groups::dialog::SESSION_SEND,
        session_id: super::DEMO_GROUP2,
        message: sentences()[3].to_owned(),
        offline: false,
        from_group: false,
        binary_bucket: Vec::new(),
        timestamp: 0,
    }))
}

/// `restore:echo` and `restore:senders` start their group chat's transcript
/// empty at each run: the lines the last run wrote would come back as
/// history (greyed) and blur what the run shows.
pub fn clear_restore_group(dir: &Path, agent: Uuid) {
    if restore_echo() || restore_senders() {
        let own = demo_transcripts_dir(&crate::settings::accounts_dir(), agent);
        clear_group_transcript(dir, &own);
    }
}

/// Remove the demo group chat's transcripts from `dir`, the undated one and
/// the dated ones ("Date in file names" writes `…-YYYY-MM.txt`, and the
/// history reads the newest of them), only when `dir` is the demo account's
/// own folder `own`. Transcripts anywhere else (a folder picked in
/// Preferences, a shared Legacy Viewer folder) are never removed: a warning
/// is logged and the files are kept. Returns how many files were removed.
fn clear_group_transcript(dir: &Path, own: &Path) -> usize {
    if !is_own_demo_folder(dir, own) {
        log::warn!(
            "restore: transcripts in {}, not the demo account's own {}: the group transcripts are kept",
            dir.display(),
            own.display()
        );
        return 0;
    }
    let stem = names::group(aurora_i18n::tr!("demo-northern-wolves"));
    let mut removed = 0;
    for path in names::all_files_for_stem(dir, &stem) {
        if path.parent() != Some(dir) || !path.is_file() {
            continue;
        }
        match std::fs::remove_file(&path) {
            Ok(()) => {
                log::info!("restore: removed {}", path.display());
                removed += 1;
            }
            Err(e) => log::warn!("restore: {} not removed: {e}", path.display()),
        }
    }
    removed
}

/// The demo account's own transcripts folder,
/// `<accounts>\<demo account uuid>\chat_logs\demo` (docs/TESTING.md).
fn demo_transcripts_dir(accounts: &Path, agent: Uuid) -> PathBuf {
    store::folder(
        accounts,
        &store::Identity {
            grid: crate::world::chat_log::grid_name(&crate::settings::GridChoice::SecondLife, "", true),
            agent,
        },
    )
}

/// Whether `dir` is the demo account's own folder `own`: the same path, or
/// the same folder once both are resolved (case, `..`, links).
fn is_own_demo_folder(dir: &Path, own: &Path) -> bool {
    if dir == own {
        return true;
    }
    match (std::fs::canonicalize(dir), std::fs::canonicalize(own)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// `restore:echo`'s steps sent so far.
static ECHO_SENT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// `restore:echo`'s next step once the group chat has rejoined (from frame
/// 600), one per call: the social poll calls every half second, so the
/// invitation's copy comes about 0.5 s after the IM, well within the
/// minute the fix compares (`session_echo::WINDOW`).
pub fn restore_echo_events(frame: u64, agent: Uuid) -> Vec<NetEvent> {
    if !restore_echo() {
        return Vec::new();
    }
    let group = super::DEMO_GROUP2;
    let s = sentences();
    let send = |text: &str| {
        NetEvent::InstantMessage(InstantMessage {
            from_agent_id: PEER,
            from_name: peer_name(),
            to_agent_id: agent,
            dialog: crate::world::groups::dialog::SESSION_SEND,
            session_id: group,
            message: text.to_owned(),
            offline: false,
            from_group: false,
            binary_bucket: Vec::new(),
            timestamp: 0,
        })
    };
    use std::sync::atomic::Ordering;
    if frame < 600 || ECHO_SENT.load(Ordering::Relaxed) >= 4 {
        return Vec::new();
    }
    match ECHO_SENT.fetch_add(1, Ordering::Relaxed) {
        0 => vec![send(s[2])],
        1 => vec![NetEvent::SessionInvite(aurora_net::SessionInvite {
            session: group,
            from: PEER,
            from_name: peer_name(),
            message: s[2].to_owned(),
            session_name: aurora_i18n::tr!("demo-northern-wolves").to_owned(),
            offline: false,
            timestamp: 0,
        })],
        2 | 3 => vec![send(s[3])],
        _ => Vec::new(),
    }
}

/// Exercise the actual account-file reader and login restoration path.
/// The second group receives no invitation/message in the ordinary demo.
pub fn seed_restore(world: &mut crate::world::World) {
    use crate::world::open_ims::{self, Conversation};
    let path = crate::settings::account_dir(&world.agent_id).join(open_ims::FILE);
    open_ims::save(
        &path,
        &[
            Conversation::Resident(PEER),
            Conversation::Group(super::DEMO_GROUP2),
            Conversation::Legacy(super::DEMO_GROUP3),
        ],
    );
    world.reopen_ims = open_ims::load(&path);
}

/// Legacy name of the peer, as an instant message carries it.
pub fn peer_name() -> String {
    format!("Nova {}", aurora_i18n::tr!("demo-example"))
}

/// The word the find bar and the History search look for (`find:none`: a
/// word the conversation does not hold).
pub fn needle() -> &'static str {
    if find_flag("none") { "zqxw" } else { "aurora" }
}

/// `find:<flag>…` (`none`, `legacy`, `narrow`): the find scenario with no
/// match, in the Legacy style, or in a window narrow enough for the rail.
pub fn find_flag(flag: &str) -> bool {
    std::env::var("AURORA_DEMO_CHATLOG").is_ok_and(|v| {
        let mut parts = v.split(':');
        parts.next() == Some("find") && parts.any(|f| f == flag)
    })
}

fn sentences() -> [&'static str; 6] {
    [
        aurora_i18n::tr!("demo-chatlog-line-1"),
        aurora_i18n::tr!("demo-chatlog-line-2"),
        aurora_i18n::tr!("demo-chatlog-line-3"),
        aurora_i18n::tr!("demo-chatlog-line-4"),
        aurora_i18n::tr!("demo-chatlog-line-5"),
        aurora_i18n::tr!("demo-chatlog-line-6"),
    ]
}

/// The synthetic Legacy Viewer of `import`, beside the demo's transcripts.
pub fn legacy_root(dir: &Path) -> PathBuf {
    dir.with_file_name("demo-legacy-viewer")
}

/// The synthetic Legacy Viewer of `shared`, beside the demo's transcripts:
/// `<root>/<account folder>/<peer>.txt` holds what the Legacy Viewer wrote,
/// rewritten at each launch, and a `conversation.log` with Nova and a second
/// resident, Tess, that Aurora lists and leaves as it is.
pub fn seed_shared(root: &Path, folder: &str, me: Uuid, own_name: &str) -> std::io::Result<()> {
    let _ = std::fs::remove_dir_all(root);
    let dir = root.join(folder);
    std::fs::create_dir_all(&dir)?;
    let peer = peer_name();
    let legacy_peer = format!("Tess {}", aurora_i18n::tr!("demo-example"));
    let now = SystemTime::now();
    let day = Duration::from_secs(86_400);
    let s = sentences();
    let mut text = String::new();
    for (i, sentence) in s.iter().take(4).enumerate() {
        let from = if i % 2 == 0 { peer.as_str() } else { own_name };
        let stamp = format::stamp(now - day * 3 + Duration::from_secs(60 * i as u64), true);
        text.push_str(&format::format_line(Some(&stamp), from, sentence).replace('\n', store::EOL));
        text.push_str(store::EOL);
    }
    let stem = names::resident(&peer);
    let path = names::file_path(&dir, &stem, None);
    std::fs::write(path.ok_or_else(|| std::io::Error::other("no file name"))?, text)?;
    let legacy_stem = names::resident(&legacy_peer);
    let legacy_stamp = format::stamp(now - day * 3, true);
    let legacy_line = format::format_line(Some(&legacy_stamp), &legacy_peer, s[0]).replace('\n', store::EOL) + store::EOL;
    if let Some(legacy_path) = names::file_path(&dir, &legacy_stem, None) {
        std::fs::write(legacy_path, legacy_line)?;
    }
    let then = conversations::now() - 3 * 86_400;
    let log = conversations::format_file(&[
        conversations::Conversation {
            time: then,
            kind: conversations::Kind::Private,
            name: peer,
            history_file: stem,
            session: conversations::private_session(me, PEER),
            participant: PEER,
            offline: false,
        },
        conversations::Conversation {
            time: then,
            kind: conversations::Kind::Private,
            name: legacy_peer,
            history_file: legacy_stem,
            session: conversations::private_session(me, LEGACY_PEER),
            participant: LEGACY_PEER,
            offline: false,
        },
    ]);
    std::fs::write(dir.join(conversations::FILE), log)
}

/// What a Legacy Viewer left for the demo account: the conversation Aurora
/// has too, earlier and with a message both have, a group, the nearby chat
/// by day, and a file of its own that is not a transcript.
pub fn seed_legacy(root: &Path, own_name: &str, stage: ImportStage) -> std::io::Result<()> {
    let _ = std::fs::remove_dir_all(root);
    if stage == ImportStage::None {
        return Ok(());
    }
    let dir = root.join(own_name.to_lowercase().replace(' ', "_"));
    std::fs::create_dir_all(&dir)?;
    let peer = peer_name();
    let now = SystemTime::now();
    let day = Duration::from_secs(86_400);
    let s = sentences();
    let line =
        |ago: Duration, from: &str, text: &str| format!("{}\n", format::format_line(Some(&format::stamp(now - ago, true)), from, text));
    let mut text = String::new();
    for (i, sentence) in s.iter().enumerate() {
        let from = if i % 2 == 0 { peer.as_str() } else { own_name };
        text.push_str(&line(day * 30 - Duration::from_secs(600 * i as u64), from, sentence));
    }
    // the message Aurora's file has too
    text.push_str(&line(day + Duration::from_secs(300), &peer, s[4]));
    let path = names::file_path(&dir, &names::resident(&peer), None);
    std::fs::write(path.ok_or_else(|| std::io::Error::other("no file name"))?, text)?;
    std::fs::write(
        dir.join("Demo Club (group).txt"),
        // the last two are the group's history written again at a login
        line(day * 3, &peer, s[0]) + &line(day * 2, own_name, s[1]) + &line(day, &peer, s[0]) + &line(day, own_name, s[1]),
    )?;
    std::fs::write(dir.join("chat-2026-10-12.txt"), line(day * 9, &peer, s[2]))?;
    // told in the result line, not imported
    std::fs::write(dir.join("Old Friend.txt"), format!("{}: {}\n", peer, s[3]))?;
    std::fs::write(dir.join("search_history.txt"), "<llsd><array /></llsd>\n")
}

/// Write the transcripts of the scenario in the demo account's folder
/// (each run starts from the same files).
pub fn seed(dir: &Path, mode: Mode, own_name: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    if let Mode::Import(_) = mode {
        // what the last run imported
        for entry in std::fs::read_dir(dir)?.flatten() {
            std::fs::remove_file(entry.path())?;
        }
        let _ = std::fs::remove_file(dir.with_extension("legacy-import.json"));
    }
    let peer = peer_name();
    let Some(path) = names::file_path(dir, &names::resident(&peer), None) else {
        return Ok(());
    };
    // on the demo grid's clock, as the service rows that cover these lines
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(scenario_now());
    let s = sentences();
    let mut text = String::new();
    let mut add = |ago: Duration, from: &str, line: &str| {
        let stamp = format::stamp(now - ago, true);
        text.push_str(&format::format_line(Some(&stamp), from, line).replace('\n', store::EOL));
        text.push_str(store::EOL);
    };
    let day = Duration::from_secs(86_400);
    if let Mode::History { .. } = mode {
        // months of conversation: a message every ten minutes
        for i in 0..LONG_MESSAGES {
            let ago = Duration::from_secs((LONG_MESSAGES - i) * 600);
            let from = if i % 3 == 1 { own_name } else { &peer };
            let body = s[(i % 6) as usize];
            add(ago, from, &format!("{body} ({})", i + 1));
        }
    } else {
        add(day * 2 + Duration::from_secs(900), &peer, s[0]);
        add(day * 2 + Duration::from_secs(840), own_name, s[1]);
        add(day * 2 + Duration::from_secs(800), &peer, &format!("{}\n{}", s[2], s[3]));
        add(day + Duration::from_secs(400), "", aurora_i18n::tr!("demo-chatlog-system"));
        add(day + Duration::from_secs(300), &peer, s[4]);
        add(day + Duration::from_secs(240), own_name, s[5]);
    }
    std::fs::write(path, text)
}

fn im(agent: Uuid, text: &str, offline: bool, timestamp: u32) -> NetEvent {
    NetEvent::InstantMessage(InstantMessage {
        from_agent_id: PEER,
        from_name: peer_name(),
        to_agent_id: agent,
        dialog: 0,
        session_id: PEER,
        message: text.into(),
        offline,
        from_group: false,
        binary_bucket: Vec::new(),
        timestamp,
    })
}

/// The message that opens the conversation.
pub fn new_message(agent: Uuid) -> NetEvent {
    im(agent, aurora_i18n::tr!("demo-chatlog-new"), false, 0)
}

/// A message of the peer.
pub fn message(agent: Uuid, text: &str) -> NetEvent {
    im(agent, text, false, 0)
}

/// What the offline message request answers: messages kept by the grid
/// while we were away, with the time they were sent.
pub fn offline_messages(agent: Uuid) -> Vec<NetEvent> {
    let now = u32::try_from(scenario_now()).unwrap_or(u32::MAX);
    vec![
        im(
            agent,
            aurora_i18n::tr!("demo-chatlog-offline-1"),
            true,
            now.saturating_sub(9 * 3600),
        ),
        im(
            agent,
            aurora_i18n::tr!("demo-chatlog-offline-2"),
            true,
            now.saturating_sub(9 * 3600 - 40),
        ),
        im(
            agent,
            aurora_i18n::tr!("demo-chatlog-offline-3"),
            true,
            now.saturating_sub(2 * 3600),
        ),
    ]
}

/// What the scenario types and scrolls: Ctrl+F then the searched word for
/// `find` and `history:find` (the shortcut goes to the window in front), the
/// wheel over the lines of the conversation window for `long:<n>:scroll`.
pub fn input_events(frame: u64) -> Vec<egui::Event> {
    let (find, scroll) = match mode() {
        Some(Mode::Find | Mode::History { find: true }) => (true, false),
        Some(Mode::Long { scroll: true, .. }) => (false, true),
        _ => return Vec::new(),
    };
    match frame {
        // the pointer over the lines of the window, then the shortcut
        296 if find => vec![egui::Event::PointerMoved(egui::pos2(300.0, 300.0))],
        300 if find => vec![egui::Event::Key {
            key: egui::Key::F,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }],
        306 if find => vec![egui::Event::Text(needle().to_owned())],
        320..=380 if scroll => vec![
            egui::Event::PointerMoved(egui::pos2(420.0, 320.0)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, 150.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: egui::Modifiers::NONE,
            },
        ],
        _ => Vec::new(),
    }
}

/// Lines of the measured conversation: mixed lengths, a link and an emoji
/// now and then, three speakers.
pub fn long_line(i: usize) -> (bool, String) {
    let s = sentences();
    let mut text = s[i % 6].to_owned();
    if i.is_multiple_of(5) {
        text.push(' ');
        text.push_str(s[(i + 1) % 6]);
        text.push(' ');
        text.push_str(s[(i + 2) % 6]);
    }
    if i.is_multiple_of(11) {
        text.push_str(" https://example.invalid/aurora ✨");
    }
    (i % 4 == 1, format!("{text} ({})", i + 1))
}

/// `service`: the residents the Chat Service knows: Nova, whose history
/// spans more than one page, overlaps the transcript and holds the
/// offline messages; Orion, with no open conversation (the conversation
/// log lists him); Tess, a short one.
pub const ORION: Uuid = Uuid::from_u128(0xA0E0_A6E1_0000_0000_0000_0000_0000_0022);
pub const TESS: Uuid = Uuid::from_u128(0xA0E0_A6E1_0000_0000_0000_0000_0000_0023);
/// The demo region's id under `service`: the service's context needs one.
pub const SERVICE_REGION: Uuid = Uuid::from_u128(0xA0E0_A6E1_0000_0000_0000_0000_5E41_0001);
const SERVICE_LIST_URL: &str = "demo://chat-service/list";
const SERVICE_HISTORY_URL: &str = "demo://chat-service/history";
/// Older rows of Nova's history, before the transcript's days.
const SERVICE_OLDER: u64 = 118;

/// The two capabilities of `service`.
pub fn service_caps() -> Vec<(String, String)> {
    if mode() != Some(Mode::Service) {
        return Vec::new();
    }
    vec![
        (crate::world::direct_history::LIST_CAP.to_owned(), SERVICE_LIST_URL.to_owned()),
        (crate::world::direct_history::HISTORY_CAP.to_owned(), SERVICE_HISTORY_URL.to_owned()),
    ]
}

/// A row of the service, `ago` before now.
fn service_row(
    agent: Uuid,
    resident: Uuid,
    from: Uuid,
    from_name: &str,
    ago: Duration,
    text: &str,
    n: u64,
) -> aurora_net::chat_service::HistoryRow {
    let when = Duration::from_secs(scenario_now()).saturating_sub(ago);
    service_row_at(agent, resident, from, from_name, when, text, n)
}

/// The demo grid's time when the scenario first needed it, in seconds: the
/// offline messages and the service rows count back from it, so that a row
/// keeps its time and its id from one reply to the next, as the grid's do,
/// and an offline message's sent time is its row's to the second (#4233:
/// counted from each reply's own time, the offline messages showed twice).
fn scenario_now() -> u64 {
    static START: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *START.get_or_init(|| {
        let skew = if service_skew() { SKEW_SECS } else { 0 };
        u64::try_from(crate::ui::bars::clock::now_unix().saturating_add(skew)).unwrap_or(0)
    })
}

/// A row of the service at `when` since the epoch.
fn service_row_at(
    agent: Uuid,
    resident: Uuid,
    from: Uuid,
    from_name: &str,
    when: Duration,
    text: &str,
    n: u64,
) -> aurora_net::chat_service::HistoryRow {
    use aurora_net::chat_service::{TimeUuidKey, UUID_EPOCH, direct_conversation_id, format_time_uuid};
    // whole seconds plus a step per row: every key distinct and in order
    let ticks = UUID_EPOCH + when.as_secs() * 10_000_000 + n;
    let key = TimeUuidKey {
        ticks,
        tail: [i8::MIN, 0, 0, 0, 0, 0, 0, (n % 100) as i8],
    };
    let created = chrono::DateTime::from_timestamp(when.as_secs() as i64, 0).unwrap_or_default();
    aurora_net::chat_service::HistoryRow {
        conversation_id: direct_conversation_id(agent, resident),
        msg_id: format_time_uuid(&key),
        key,
        from_id: from,
        from_name: from_name.to_owned(),
        message: text.to_owned(),
        dialog: 0,
        created_at: created.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
    }
}

/// A resident's whole history on the service, newest first.
fn service_history(agent: Uuid, resident: Uuid) -> Vec<aurora_net::chat_service::HistoryRow> {
    let own = "Aurora Demo";
    let s = sentences();
    let day = Duration::from_secs(86_400);
    let mut rows = Vec::new();
    let mut n = 0;
    let mut add = |rows: &mut Vec<_>, from: Uuid, name: &str, ago: Duration, text: &str| {
        n += 1;
        rows.push(service_row(agent, resident, from, name, ago, text, n));
    };
    if resident == PEER {
        let peer = peer_name();
        // weeks before the transcript: more than one page in all
        for i in 0..SERVICE_OLDER {
            let ago = day * 20 - Duration::from_secs(i * 3 * 3600);
            let (from, name) = if i % 3 == 1 { (agent, own) } else { (PEER, peer.as_str()) };
            add(&mut rows, from, name, ago, &format!("{} ({})", s[(i % 6) as usize], i + 1));
        }
        // the transcript's lines, which the archive now covers
        add(&mut rows, PEER, &peer, day * 2 + Duration::from_secs(900), s[0]);
        add(&mut rows, agent, own, day * 2 + Duration::from_secs(840), s[1]);
        add(&mut rows, PEER, &peer, day + Duration::from_secs(300), s[4]);
        add(&mut rows, agent, own, day + Duration::from_secs(240), s[5]);
        // the messages kept while we were away, which the IM also delivers
        add(
            &mut rows,
            PEER,
            &peer,
            Duration::from_secs(9 * 3600),
            aurora_i18n::tr!("demo-chatlog-offline-1"),
        );
        add(
            &mut rows,
            PEER,
            &peer,
            Duration::from_secs(9 * 3600 - 40),
            aurora_i18n::tr!("demo-chatlog-offline-2"),
        );
        add(
            &mut rows,
            PEER,
            &peer,
            Duration::from_secs(2 * 3600),
            aurora_i18n::tr!("demo-chatlog-offline-3"),
        );
        // the clock scenario's live IM, on the grid's clock
        if let Some(at) = LIVE_RECEIVED.lock().ok().and_then(|live| *live) {
            n += 1;
            let text = aurora_i18n::tr!("demo-chatlog-new");
            rows.push(service_row_at(agent, resident, PEER, &peer, Duration::from_secs(at), text, n));
        }
        // service:recvim's live traffic, as the grid keeps it
        for (at, from, name, text, dialog) in LIVE_ROWS.lock().map(|rows| rows.clone()).unwrap_or_default() {
            n += 1;
            let mut row = service_row_at(agent, resident, from, &name, Duration::from_secs(at), &text, n);
            row.dialog = dialog;
            rows.push(row);
        }
    } else if resident == ORION {
        let name = format!("Orion {}", aurora_i18n::tr!("demo-example"));
        add(&mut rows, ORION, &name, day * 3, s[2]);
        add(&mut rows, agent, own, day * 3 - Duration::from_secs(60), s[3]);
    } else if resident == TESS {
        add(&mut rows, TESS, "tesstouch", day * 5, s[4]);
    }
    rows.reverse();
    rows
}

fn wire_row(row: &aurora_net::chat_service::HistoryRow) -> aurora_llsd::Llsd {
    let mut m = aurora_llsd::Llsd::new_map();
    m.insert("conversation_id", row.conversation_id.clone());
    m.insert("msg_id", row.msg_id.clone());
    m.insert("from_id", row.from_id.to_string());
    m.insert("from_name", row.from_name.clone());
    m.insert("message", row.message.clone());
    m.insert("dialog", row.dialog);
    m.insert("created_at", row.created_at.clone());
    m
}

/// The demo's Chat Service: the conversation list, and a resident's
/// history by pages of 100 before the cursor.
pub fn service_reply(agent: Uuid, id: u64, url: &str, body: Option<&aurora_llsd::Llsd>) -> NetEvent {
    use aurora_llsd::Llsd;
    let ok = |body: Llsd| NetEvent::ChatServiceResponse {
        id,
        status: 200,
        body: Some(body),
    };
    let not_found = NetEvent::ChatServiceResponse {
        id,
        status: 404,
        body: None,
    };
    match (url, body) {
        (SERVICE_LIST_URL, None) => {
            let direct = |resident: Uuid, last_msg_id: String| {
                let mut entry = Llsd::new_map();
                entry.insert("conversation_type", "direct");
                entry.insert("conversation_id", aurora_net::chat_service::direct_conversation_id(agent, resident));
                entry.insert("other_participant_id", resident.to_string());
                entry.insert("last_msg_id", last_msg_id);
                entry
            };
            let mut list = [PEER, ORION, TESS]
                .into_iter()
                .filter_map(|resident| Some(direct(resident, service_history(agent, resident).into_iter().next()?.msg_id)))
                .collect::<Vec<_>>();
            if service_self() {
                // Nova's token: a skipped entry's token is never used.
                let token = list.first().map(|e| e.get("last_msg_id").as_str().to_owned()).unwrap_or_default();
                list.insert(list.len().min(1), direct(agent, token));
            }
            ok(Llsd::Array(list))
        }
        (SERVICE_HISTORY_URL, Some(body)) => {
            let conversation = body.get("conversation_id").as_str().to_owned();
            let Some(resident) = [PEER, ORION, TESS]
                .into_iter()
                .find(|r| aurora_net::chat_service::direct_conversation_id(agent, *r) == conversation)
            else {
                return not_found;
            };
            let cursor = Some(body.get("before_msg_id").as_str().to_owned()).filter(|c| !c.is_empty());
            let rows: Vec<Llsd> = service_history(agent, resident)
                .iter()
                .skip_while(|r| cursor.as_ref().is_some_and(|c| &r.msg_id != c))
                .skip(usize::from(cursor.is_some()))
                .take(aurora_net::chat_service::HISTORY_LIMIT as usize)
                .map(wire_row)
                .collect();
            let mut page = Llsd::new_map();
            page.insert("conversation_id", conversation);
            page.insert("limit", aurora_net::chat_service::HISTORY_LIMIT);
            page.insert("messages", rows);
            if let Some(c) = cursor {
                page.insert("before_msg_id", c);
            }
            ok(page)
        }
        _ => not_found,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `restore:echo` empties its group's transcripts, undated and dated,
    /// only in the demo account's own folder: the other conversations there
    /// and every transcript in any other folder (a folder picked in
    /// Preferences, a shared Legacy Viewer one) are kept.
    #[test]
    fn restore_echo_never_removes_a_transcript_outside_the_demo_folder() {
        let root = std::env::temp_dir().join(format!("aurora-echo-clear-{}", Uuid::new_v4()));
        let agent = Uuid::from_u128(0xdec0);
        let own = demo_transcripts_dir(&root.join("accounts"), agent);
        assert!(own.ends_with(std::path::Path::new(&agent.to_string()).join("chat_logs").join("demo")));
        let stem = names::group(aurora_i18n::tr!("demo-northern-wolves"));
        let other = names::group("Builders");
        let shared = root.join("my chat logs");
        // per folder: the group's undated file, two dated ones, another group
        let mut files = Vec::new();
        for dir in [&own, &shared] {
            std::fs::create_dir_all(dir).expect("test folder");
            let paths = [
                names::file_path(dir, &stem, None),
                names::file_path(dir, &stem, Some((2026, 11, 30))),
                names::file_path(dir, &stem, Some((2026, 12, 11))),
                names::file_path(dir, &other, Some((2026, 12, 11))),
            ];
            for path in paths {
                let path = path.expect("group file name");
                std::fs::write(&path, "[2026/12/11 10:00] Nova: kept\r\n").expect("test transcript");
                files.push(path);
            }
        }
        let (own_files, shared_files) = files.split_at(4);
        assert!(own_files[1].to_string_lossy().ends_with("-2026-11.txt"), "{:?}", own_files[1]);
        // the transcripts are elsewhere: refused, every file is kept
        assert_eq!(clear_group_transcript(&shared, &own), 0);
        assert!(shared_files.iter().all(|f| f.is_file()));
        // a folder that only looks like the demo's, elsewhere: refused too
        let lookalike = root.join("elsewhere").join(agent.to_string()).join("chat_logs").join("demo");
        assert_eq!(clear_group_transcript(&lookalike, &own), 0);
        // the demo account's own folder: the group's three files go, the
        // other group's stays
        assert_eq!(clear_group_transcript(&own, &own), 3);
        assert!(own_files[..3].iter().all(|f| !f.exists()), "{own_files:?}");
        assert!(own_files[3].is_file());
        assert!(shared_files.iter().all(|f| f.is_file()));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// `restore:senders` writes its transcript only where there is none: one
    /// that could not be removed is kept as it is.
    #[test]
    fn restore_senders_never_writes_over_a_transcript() {
        let root = std::env::temp_dir().join(format!("aurora-senders-new-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).expect("test folder");
        let path = root.join("group.txt");
        write_new(&path, "first").expect("a new transcript");
        let again = write_new(&path, "second").expect_err("a transcript is there");
        assert_eq!(again.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read_to_string(&path).expect("kept"), "first");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Without `restore:senders`' own transcript, or once the transcripts go
    /// into another folder, its resident says nothing.
    #[test]
    fn restore_senders_is_silent_without_its_transcript() {
        let (own, other) = (Path::new("own"), Path::new("other"));
        let spoke = std::sync::atomic::AtomicBool::new(false);
        let event = |frame, seeded, dir| senders_event(frame, Uuid::from_u128(1), seeded, dir, &spoke);
        assert!(event(10_000, None, Some(own)).is_none(), "no transcript written");
        assert!(event(10_000, None, None).is_none(), "nor a folder");
        assert!(event(10_000, Some(own), Some(other)).is_none(), "another folder picked");
        assert!(event(10_000, Some(own), None).is_none(), "no folder any more");
        assert!(event(899, Some(own), Some(own)).is_none(), "too early");
        assert!(event(900, Some(own), Some(own)).is_some(), "its own transcript");
        assert!(event(901, Some(own), Some(own)).is_none(), "once only");
    }

    /// Each offline message's sent time is its service row's to the second,
    /// and the service answers the same rows every time: the history then
    /// shows each offline message once (#4233).
    #[test]
    fn the_offline_messages_and_their_service_rows_share_their_second() {
        let agent = Uuid::from_u128(1);
        let rows = service_history(agent, PEER);
        assert_eq!(rows, service_history(agent, PEER), "a later reply has the same rows");
        for event in offline_messages(agent) {
            let NetEvent::InstantMessage(im) = event else {
                panic!("an offline message is an IM");
            };
            let row = rows.iter().find(|r| r.message == im.message).expect("the service keeps it");
            let created = aurora_net::chat_service::created_at_seconds(&row.created_at).expect("a time");
            assert_eq!(created as u32, im.timestamp, "{}", im.message);
        }
    }
}
