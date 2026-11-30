//! Whether the user's session is locked: the `LockedHint` of the session
//! in systemd-logind (`org.freedesktop.login1` on the system bus; the
//! session `auto`, the viewer's own or else the user's display session),
//! which the screen locker sets while it holds the screens. A thread of its
//! own reads it, then follows its changes: nothing waits on the bus in the
//! frame. Linux only; without logind (another init system, no system bus)
//! the session never counts as locked.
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
        if let Err(e) = std::thread::Builder::new()
            .name("session-lock".into())
            .spawn(move || logind::follow(&locked))
        {
            log::warn!("session lock: not followed ({e})");
        }
        lock
    }

    pub fn locked(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

mod logind {
    use std::sync::atomic::{AtomicBool, Ordering};

    use zbus::blocking::{Connection, Proxy};
    use zbus::zvariant::OwnedObjectPath;

    const DEST: &str = "org.freedesktop.login1";

    pub(super) fn follow(locked: &AtomicBool) {
        let session = match session() {
            Ok(session) => session,
            Err(e) => {
                log::info!("session lock: not followed, no logind session ({e})");
                return;
            }
        };
        log::info!("session lock: following logind's session {}", session.path());
        // (the value at the time first, then each change)
        for change in session.receive_property_changed::<bool>("LockedHint") {
            match change.get() {
                Ok(now) => {
                    if locked.swap(now, Ordering::Relaxed) != now {
                        log::info!("session lock: {}", if now { "locked" } else { "unlocked" });
                    }
                }
                Err(e) => log::debug!("session lock: LockedHint not read ({e})"),
            }
        }
        // the bus closed: nothing tells the lock any more
        locked.store(false, Ordering::Relaxed);
        log::info!("session lock: logind's session no longer followed");
    }

    fn session() -> zbus::Result<Proxy<'static>> {
        let bus = Connection::system()?;
        let manager = Proxy::new_owned(bus.clone(), DEST, "/org/freedesktop/login1", "org.freedesktop.login1.Manager")?;
        let path: OwnedObjectPath = manager.call("GetSession", &("auto",))?;
        Proxy::new_owned(bus, DEST, path, "org.freedesktop.login1.Session")
    }
}
