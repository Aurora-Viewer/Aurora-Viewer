//! Whether the user's session is locked, as the screen lockers tell it on
//! the buses. Locked while any of them says so:
//! - the `LockedHint` of the user's session in systemd-logind
//!   (`org.freedesktop.login1` on the system bus; the session `auto`, the
//!   viewer's own or else the user's display session), which GNOME Shell
//!   sets while its lock screen is up;
//! - a screen saver active on the session bus: the freedesktop one
//!   (`org.freedesktop.ScreenSaver`, held by KDE's screen locker and, as
//!   seen with hypridle 0.1.8, by hypridle) and GNOME Shell's (the
//!   interface `org.gnome.ScreenSaver`, on the bus name
//!   `org.gnome.Shell.ScreenShield`): `GetActive` first, then each
//!   `ActiveChanged`.
//!
//! Both kinds are followed because neither covers every desktop: hyprlock
//! locks through ext-session-lock and sets no `LockedHint`, and hypridle,
//! which starts it, reports the lock only as the freedesktop screen saver
//! (as seen with hypridle 0.1.8). A source that is missing (no logind, no
//! screen saver on the bus) never counts. One thread of its own
//! (`session-lock`) follows them all: nothing waits on a bus in the frame.
//! Linux only.
//!
//! On Wayland a locked screen hides every window as a minimise does
//! (window_hidden.rs): the mute when minimised waits the lock out, as on
//! Windows and X11, where a locked screen leaves the window as it is.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Default)]
pub(crate) struct SessionLock(Arc<AtomicBool>);

impl SessionLock {
    /// Follows the session's lock from now on.
    pub fn follow() -> Self {
        let lock = Self::default();
        let locked = lock.0.clone();
        // (the thread lives as long as the process: the buses are followed
        // until the exit, with nothing to hand back)
        if let Err(e) = std::thread::Builder::new()
            .name("session-lock".into())
            .spawn(move || futures_lite::future::block_on(bus::follow(&locked)))
        {
            log::warn!("session lock: not followed ({e})");
        }
        lock
    }

    pub fn locked(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// A screen saver on the session bus: the name that holds it, and the
/// object and interface of its `GetActive` and `ActiveChanged`.
#[derive(Clone, Copy)]
struct Saver {
    name: &'static str,
    path: &'static str,
    interface: &'static str,
}

/// The freedesktop screen saver, and GNOME Shell's, whose interface is on
/// the name `org.gnome.Shell.ScreenShield` (js/ui/shellDBus.js).
const SAVERS: [Saver; 2] = [
    Saver {
        name: "org.freedesktop.ScreenSaver",
        path: "/org/freedesktop/ScreenSaver",
        interface: "org.freedesktop.ScreenSaver",
    },
    Saver {
        name: "org.gnome.Shell.ScreenShield",
        path: "/org/gnome/ScreenSaver",
        interface: "org.gnome.ScreenSaver",
    },
];

/// Who said it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    Logind,
    /// The screen saver of `SAVERS` at that index.
    Saver(usize),
}

/// What each source said last.
#[derive(Debug, Default)]
struct Sources {
    logind: bool,
    savers: [bool; SAVERS.len()],
}

impl Sources {
    fn locked(&self) -> bool {
        self.logind || self.savers.contains(&true)
    }

    /// `source` says the session is `locked` or not: the session's lock,
    /// when that changes it.
    fn said(&mut self, source: Source, locked: bool) -> Option<bool> {
        let before = self.locked();
        match source {
            Source::Logind => self.logind = locked,
            Source::Saver(i) => self.savers[i] = locked,
        }
        let now = self.locked();
        (now != before).then_some(now)
    }
}

mod bus {
    use std::pin::Pin;
    use std::sync::atomic::{AtomicBool, Ordering};

    use futures_lite::{Stream, StreamExt, stream};
    use zbus::message::Type;
    use zbus::zvariant::OwnedObjectPath;
    use zbus::{Connection, MatchRule, Message, MessageStream, Proxy};

    use super::{SAVERS, Saver, Source, Sources};

    const LOGIND: &str = "org.freedesktop.login1";

    type Said = Pin<Box<dyn Stream<Item = (Source, bool)>>>;

    pub(super) async fn follow(locked: &AtomicBool) {
        let mut said: Said = stream::pending().boxed_local();
        let mut followed = 0;
        match Connection::system().await {
            Ok(system) => match logind(system).await {
                Ok(changes) => {
                    said = said.or(forever(changes, Source::Logind)).boxed_local();
                    followed += 1;
                }
                Err(e) => log::info!("session lock: no logind session ({e})"),
            },
            Err(e) => log::info!("session lock: no system bus ({e})"),
        }
        match Connection::session().await {
            Ok(bus) => {
                for (i, saver) in SAVERS.iter().enumerate() {
                    match screen_saver(&bus, saver).await {
                        Ok(changes) => {
                            said = said.or(forever(changes, Source::Saver(i))).boxed_local();
                            followed += 1;
                        }
                        Err(e) => log::debug!("session lock: {} not followed ({e})", saver.name),
                    }
                }
            }
            Err(e) => log::info!("session lock: no session bus ({e})"),
        }
        if followed == 0 {
            return;
        }
        let mut sources = Sources::default();
        while let Some((source, now)) = said.next().await {
            if let Some(now) = sources.said(source, now) {
                locked.store(now, Ordering::Relaxed);
                let by = match source {
                    Source::Logind => "logind's LockedHint",
                    Source::Saver(i) => SAVERS[i].name,
                };
                log::info!("session lock: {} ({by})", if now { "locked" } else { "unlocked" });
            }
        }
    }

    /// What `source` says, then unlocked once its bus closes (nothing tells
    /// the lock any more), and never an end: the merged streams would end
    /// with the first that does.
    fn forever(changes: impl Stream<Item = bool> + 'static, source: Source) -> impl Stream<Item = (Source, bool)> {
        changes
            .chain(stream::once(false))
            .map(move |locked| (source, locked))
            .chain(stream::pending())
    }

    /// The `LockedHint` of the user's session, on `bus` (the system bus):
    /// its value, then each change.
    pub(super) async fn logind(bus: Connection) -> zbus::Result<impl Stream<Item = bool>> {
        let manager = Proxy::new(&bus, LOGIND, "/org/freedesktop/login1", "org.freedesktop.login1.Manager").await?;
        let path: OwnedObjectPath = manager.call("GetSession", &("auto",)).await?;
        let session = Proxy::new_owned(bus, LOGIND, path, "org.freedesktop.login1.Session").await?;
        log::info!("session lock: following logind's session {}", session.path());
        // The value at the time comes first: zbus 5's `receive_property_changed`
        // yields the current value before the changes, and its proxies cache
        // their properties (lazily, the default) as that needs.
        let changes = session.receive_property_changed::<bool>("LockedHint").await;
        Ok(changes
            .then(|change| async move {
                change
                    .get()
                    .await
                    .inspect_err(|e| log::debug!("session lock: LockedHint not read ({e})"))
                    .ok()
            })
            .filter_map(|locked| locked))
    }

    /// Whether `saver` is active: `GetActive`, then each `ActiveChanged`,
    /// from any object of its name (KDE's is on two), and inactive once
    /// its name has no owner (the screen saver quit or crashed, its last
    /// word unsaid); asked again when the name has a new owner (restarted,
    /// perhaps with the screens locked). Subscribed before the question, so
    /// that no change is missed; a screen saver that is not there answers
    /// nothing, and says nothing until one takes its name.
    pub(super) async fn screen_saver(bus: &Connection, saver: &Saver) -> zbus::Result<impl Stream<Item = bool> + use<>> {
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(saver.name)?
            .interface(saver.interface)?
            .member("ActiveChanged")?
            .build();
        let changes = MessageStream::for_match_rule(rule, bus, Some(8)).await?;
        let owners = zbus::fdo::DBusProxy::new(bus)
            .await?
            .receive_name_owner_changed_with_args(&[(0, saver.name)])
            .await?;
        let now = get_active(bus, saver).await;
        if let Some(on) = now {
            log::info!("session lock: following the screen saver {} (active {on})", saver.name);
        }
        let name = saver.name;
        let changes = changes.filter_map(move |message| match message {
            Ok(message) => active(name, &message),
            Err(e) => {
                log::debug!("session lock: a signal of {name} not read ({e})");
                None
            }
        });
        let (bus, saver) = (bus.clone(), *saver);
        let owners = owners
            .then(move |signal| {
                let bus = bus.clone();
                async move {
                    let gone = match signal.args() {
                        Ok(args) => args.new_owner().is_none(),
                        Err(e) => {
                            log::debug!("session lock: an owner change of {name} not read ({e})");
                            return None;
                        }
                    };
                    if gone {
                        log::debug!("session lock: {name} has no owner any more");
                        return Some(false);
                    }
                    log::debug!("session lock: {name} has a new owner");
                    get_active(&bus, &saver).await
                }
            })
            .filter_map(|active| active);
        Ok(stream::iter(now).chain(changes.or(owners)))
    }

    /// The screen saver's answer to `GetActive`; none when nobody answers.
    async fn get_active(bus: &Connection, saver: &Saver) -> Option<bool> {
        match bus
            .call_method(Some(saver.name), saver.path, Some(saver.interface), "GetActive", &())
            .await
        {
            Ok(reply) => active(saver.name, &reply),
            Err(e) => {
                log::debug!("session lock: {} does not answer ({e})", saver.name);
                None
            }
        }
    }

    /// Whether the screen saver `name` is active, as its reply or signal
    /// says; a malformed one says nothing.
    fn active(name: &str, message: &Message) -> Option<bool> {
        message
            .body()
            .deserialize::<bool>()
            .inspect_err(|e| log::debug!("session lock: {name} sent no active state ({e})"))
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_source_locks_the_session() {
        let mut sources = Sources::default();
        assert!(!sources.locked());
        assert_eq!(sources.said(Source::Saver(0), false), None, "nothing changed");
        // hyprlock: only the freedesktop screen saver (hypridle, as seen
        // with 0.1.8) says it
        assert_eq!(sources.said(Source::Saver(0), true), Some(true));
        assert_eq!(sources.said(Source::Saver(0), false), Some(false));
        // GNOME: logind and its own screen saver, in either order
        assert_eq!(sources.said(Source::Logind, true), Some(true));
        assert_eq!(sources.said(Source::Saver(1), true), None, "already locked");
        assert_eq!(sources.said(Source::Logind, false), None, "the screen saver still says it");
        assert_eq!(sources.said(Source::Saver(1), false), Some(false));
        assert!(!sources.locked());
    }

    /// A message bus of the test's own (dbus-daemon), gone with it.
    struct TestBus {
        daemon: std::process::Child,
        dir: std::path::PathBuf,
        address: String,
    }

    impl TestBus {
        /// None without dbus-daemon.
        fn start() -> Option<Self> {
            use std::io::BufRead;
            let dir = std::env::temp_dir().join(format!("aurora-session-lock-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).ok()?;
            let config = dir.join("bus.conf");
            let rules = format!(
                "<busconfig><type>session</type><listen>unix:dir={}</listen><auth>EXTERNAL</auth>\
                 <policy context=\"default\"><allow send_destination=\"*\" eavesdrop=\"true\"/>\
                 <allow eavesdrop=\"true\"/><allow own=\"*\"/></policy></busconfig>",
                dir.display()
            );
            std::fs::write(&config, rules).ok()?;
            let daemon = std::process::Command::new("dbus-daemon")
                .arg(format!("--config-file={}", config.display()))
                .args(["--nofork", "--print-address"])
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn();
            let Ok(mut daemon) = daemon else {
                let _ = std::fs::remove_dir_all(&dir);
                return None;
            };
            let mut address = String::new();
            if let Some(out) = daemon.stdout.take() {
                let _ = std::io::BufReader::new(out).read_line(&mut address);
            }
            let bus = Self {
                daemon,
                dir,
                address: address.trim().to_owned(),
            };
            (!bus.address.is_empty()).then_some(bus)
        }
    }

    impl Drop for TestBus {
        fn drop(&mut self) {
            let _ = self.daemon.kill();
            let _ = self.daemon.wait();
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// A freedesktop screen saver that answers `GetActive`.
    struct FakeSaver(bool);

    #[zbus::interface(name = "org.freedesktop.ScreenSaver")]
    impl FakeSaver {
        fn get_active(&self) -> bool {
            self.0
        }
    }

    /// The next value, or None after `wait`.
    async fn within<S: futures_lite::Stream<Item = bool> + Unpin>(said: &mut S, wait: std::time::Duration) -> Option<bool> {
        use futures_lite::StreamExt;
        futures_lite::future::race(said.next(), async {
            async_io::Timer::after(wait).await;
            None
        })
        .await
    }

    /// The next value of a step that expects one, or None after 5 s: the
    /// test binary runs thousands of tests at once, and a bus round trip
    /// can wait its turn for well over a second.
    async fn next_within<S: futures_lite::Stream<Item = bool> + Unpin>(said: &mut S) -> Option<bool> {
        within(said, std::time::Duration::from_secs(5)).await
    }

    #[test]
    fn a_screen_saver_is_asked_then_followed_and_a_missing_one_says_nothing() {
        let Some(bus) = TestBus::start() else {
            eprintln!("no dbus-daemon: the screen saver's bus test is skipped");
            return;
        };
        let saver = &SAVERS[0];
        futures_lite::future::block_on(async {
            let service = zbus::connection::Builder::address(bus.address.as_str())?
                .name(saver.name)?
                .serve_at(saver.path, FakeSaver(true))?
                .build()
                .await?;
            let client = zbus::connection::Builder::address(bus.address.as_str())?.build().await?;
            let mut said = Box::pin(bus::screen_saver(&client, saver).await?);
            assert_eq!(next_within(&mut said).await, Some(true), "GetActive first");
            service
                .emit_signal(None::<&str>, "/ScreenSaver", saver.interface, "ActiveChanged", &(false,))
                .await?;
            assert_eq!(next_within(&mut said).await, Some(false), "then ActiveChanged, from any object");
            service
                .emit_signal(None::<&str>, saver.path, saver.interface, "ActiveChanged", &(true,))
                .await?;
            assert_eq!(next_within(&mut said).await, Some(true));
            service.release_name(saver.name).await?;
            assert_eq!(next_within(&mut said).await, Some(false), "a screen saver gone says no more lock");
            service.request_name(saver.name).await?;
            assert_eq!(next_within(&mut said).await, Some(true), "back, it is asked again");
            let missing = Saver {
                name: "org.example.NoScreenSaver",
                path: "/org/example/NoScreenSaver",
                interface: "org.example.NoScreenSaver",
            };
            let mut nothing = Box::pin(bus::screen_saver(&client, &missing).await?);
            // (a step that expects silence waits 1 s)
            let silence = within(&mut nothing, std::time::Duration::from_secs(1)).await;
            assert_eq!(silence, None, "a missing screen saver never counts");
            zbus::Result::Ok(())
        })
        .expect("the test bus answers");
    }

    const FAKE_SESSION: &str = "/org/freedesktop/login1/session/test";

    /// logind's manager, which names the session `auto` is.
    struct FakeManager;

    #[zbus::interface(name = "org.freedesktop.login1.Manager")]
    impl FakeManager {
        fn get_session(&self, id: &str) -> zbus::fdo::Result<zbus::zvariant::OwnedObjectPath> {
            if id != "auto" {
                return Err(zbus::fdo::Error::Failed(format!("no session {id}")));
            }
            zbus::zvariant::OwnedObjectPath::try_from(FAKE_SESSION).map_err(|e| zbus::fdo::Error::Failed(e.to_string()))
        }
    }

    /// A logind session and its `LockedHint`.
    struct FakeSession(bool);

    #[zbus::interface(name = "org.freedesktop.login1.Session")]
    impl FakeSession {
        #[zbus(property)]
        fn locked_hint(&self) -> bool {
            self.0
        }
    }

    #[test]
    fn logind_s_locked_hint_is_read_then_followed() {
        let Some(bus) = TestBus::start() else {
            eprintln!("no dbus-daemon: logind's bus test is skipped");
            return;
        };
        futures_lite::future::block_on(async {
            let service = zbus::connection::Builder::address(bus.address.as_str())?
                .name("org.freedesktop.login1")?
                .serve_at("/org/freedesktop/login1", FakeManager)?
                .serve_at(FAKE_SESSION, FakeSession(true))?
                .build()
                .await?;
            let client = zbus::connection::Builder::address(bus.address.as_str())?.build().await?;
            let mut said = Box::pin(bus::logind(client).await?);
            assert_eq!(next_within(&mut said).await, Some(true), "the value at the time first");
            let session = service.object_server().interface::<_, FakeSession>(FAKE_SESSION).await?;
            session.get_mut().await.0 = false;
            session.get().await.locked_hint_changed(session.signal_emitter()).await?;
            assert_eq!(next_within(&mut said).await, Some(false), "then each change");
            zbus::Result::Ok(())
        })
        .expect("the test bus answers");
    }
}
