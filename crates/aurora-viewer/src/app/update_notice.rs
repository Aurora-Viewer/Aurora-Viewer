//! The notice of a new Aurora version found by a periodic check
//! (`updater.rs`), or by the check at launch once the login went on: a card
//! of the notifications in the world, the update window on the login screen;
//! while the world loads it waits.

use super::*;
use crate::world::notifications::{Data, Kind, Response};

impl App {
    /// The new version a periodic check found: its notice in the world, the
    /// update window on the login screen (it has no notifications).
    pub(super) fn update_notice(&mut self) {
        // a probe that timed out when the card was raised, then a later
        // check that found the folder protected: the card's button says
        // so too, not only its action
        if self.updater.blocked.is_some() {
            mark_cards_blocked(&mut self.world.notifications.list);
        }
        // while the login runs and the world loads, the notice waits: a
        // window opened now would stay over the world once it shows (#4168).
        // A login only queued never starts while a required update blocks
        // it: that update shows at once. An optional one also waits there
        // when the user closed the window of its check
        if notice_waits(
            matches!(self.screen, Screen::Login),
            login_going(self.login_form.busy, self.login_form.login_queued(), self.updater.required()) || self.updater.notice_held(),
            matches!(self.screen, Screen::World),
        ) {
            return;
        }
        let Some(notice) = self.updater.take_notice().or_else(|| self.demo_update_notice()) else {
            return;
        };
        if !matches!(self.screen, Screen::World) {
            self.updater.open = true;
            return;
        }
        // one card per version: a newer one, or the same one downloaded,
        // replaces the card still waiting
        self.world.notifications.list.retain(|n| !matches!(n.data, Data::Update { .. }));
        let (title, body) = if notice.ready {
            (
                aurora_i18n::tr!("update-notice-ready-title", version = notice.version.clone()),
                aurora_i18n::tr!("update-ready").to_owned(),
            )
        } else {
            (
                aurora_i18n::tr!("update-notice-title", version = notice.version.clone()),
                aurora_i18n::tr!(
                    "update-notice-body",
                    current = aurora_version::version().to_owned(),
                    version = notice.version.clone()
                ),
            )
        };
        self.world.notifications.push(
            Kind::Info,
            title,
            body,
            Data::Update {
                version: notice.version,
                ready: notice.ready,
                blocked: self.updater.blocked.is_some(),
            },
        );
    }

    /// AURORA_DEMO_UPDATE_NOTICE=1|ready: the notice of a made-up version,
    /// once the world is shown (frame 700). Its buttons only close it: the
    /// demo checks for nothing.
    fn demo_update_notice(&self) -> Option<crate::updater::Notice> {
        if !self.demo || self.frame_count != 700 || !matches!(self.screen, Screen::World) {
            return None;
        }
        let mode = std::env::var("AURORA_DEMO_UPDATE_NOTICE").ok()?;
        Some(crate::updater::Notice {
            version: "9.9.9".into(),
            ready: mode == "ready",
        })
    }

    /// The notice's buttons: Update downloads in the update window, Install
    /// (downloaded already) opens it on its install step. Later and the
    /// close button leave it until the next launch. The card itself goes
    /// with the usual answer (`World::respond_notification`).
    pub(super) fn update_notice_answer(&mut self, id: u64, r: &Response) {
        let offered = self.updater.release.as_ref().map(|r| r.version.as_str());
        let Some((ready, blocked, same)) = self.world.notifications.list.iter().find_map(|n| match &n.data {
            Data::Update { version, ready, blocked } if n.id == id => Some((*ready, *blocked, Some(version.as_str()) == offered)),
            _ => None,
        }) else {
            return;
        };
        if !matches!(r, Response::Accept) || !self.updater.enabled {
            return;
        }
        self.notif_ui.open = false;
        if notice_opens_window(
            ready,
            blocked,
            self.updater.blocked.is_some(),
            same && matches!(self.updater.state, crate::updater::State::Offer),
        ) {
            self.updater.open = true;
        } else {
            self.updater.download(self.net.runtime());
        }
    }
}

/// Whether the notice's Update opens the update window instead of starting
/// the download. A card raised while the folder could still be written
/// (`card_blocked` false) checks the updater's own answer too: a slow probe
/// may have found the folder protected since. `offer`: the version the card
/// names is still the one offered; after a change of channel another may be.
fn notice_opens_window(ready: bool, card_blocked: bool, updater_blocked: bool, offer: bool) -> bool {
    ready || card_blocked || updater_blocked || !offer
}

/// Marks the waiting update cards blocked, so that their button reads
/// "How to update…" once the updater knows this installation cannot
/// install the release.
fn mark_cards_blocked(list: &mut [crate::world::notifications::Notification]) {
    for n in list {
        if let Data::Update { ready: false, blocked, .. } = &mut n.data {
            *blocked = true;
        }
    }
}

/// A notice waits from the login's start until the world shows (#4168):
/// `login_screen` with `held` is a login under way (or the check's window
/// closed by the user), neither screen the world loading. A login that
/// fails brings the screen back, and the notice then opens the window there.
fn notice_waits(login_screen: bool, held: bool, world: bool) -> bool {
    if login_screen { held } else { !world }
}

/// A login runs, or one asked for is about to and nothing stops it.
fn login_going(busy: bool, queued: bool, update_required: bool) -> bool {
    busy || queued && !update_required
}

/// The check at launch answers on the login screen only while no login is
/// under way: later, it answers as a periodic check does (a notice).
pub(super) fn login_not_started(login_screen: bool, login_busy: bool) -> bool {
    login_screen && !login_busy
}

#[cfg(test)]
mod tests {
    use super::{login_going, login_not_started, mark_cards_blocked, notice_opens_window, notice_waits};

    /// A saved account's login counts from the click, through its animation
    /// and the read of its password, unless a required update stops it.
    #[test]
    fn a_queued_login_holds_the_notice_unless_the_update_is_required() {
        let mut form = crate::ui::login::LoginForm::default();
        assert!(!form.login_queued());
        form.pending_connect = Some(0);
        assert!(form.login_queued());
        form.pending_connect = None;
        form.auto_login = Some(("grid".into(), "jane doe".into()));
        assert!(form.login_queued());
        form.auto_login_refused = true;
        assert!(!form.login_queued(), "only Try again starts it now");

        assert!(login_going(false, true, false) && !login_going(false, true, true));
        assert!(login_going(true, false, true) && !login_going(false, false, false));
    }

    #[test]
    fn a_late_notice_waits_from_the_login_to_the_world() {
        // login screen, idle: the window opens there
        assert!(!notice_waits(true, false, false) && login_not_started(true, false));
        // login under way, then loading: it waits, and the check answers late
        assert!(notice_waits(true, true, false) && !login_not_started(true, true));
        assert!(notice_waits(false, false, false) && !login_not_started(false, false));
        // the world: a card
        assert!(!notice_waits(false, false, true));
    }
    use crate::world::notifications::{Data, Kind, Notifications};

    #[test]
    fn a_card_raised_before_the_folder_was_found_protected_says_how_to_update() {
        let mut notifications = Notifications::default();
        notifications.push(
            Kind::Info,
            "v9.9.9",
            "",
            Data::Update {
                version: "9.9.9".into(),
                ready: false,
                blocked: false,
            },
        );
        notifications.push(
            Kind::Info,
            "v9.9.9",
            "",
            Data::Update {
                version: "9.9.9".into(),
                ready: true,
                blocked: false,
            },
        );
        mark_cards_blocked(&mut notifications.list);
        let flags: Vec<_> = notifications
            .list
            .iter()
            .filter_map(|n| match n.data {
                Data::Update { ready, blocked, .. } => Some((ready, blocked)),
                _ => None,
            })
            .collect();
        // the offer's card turns; a downloaded update's Install stays
        assert!(flags.contains(&(false, true)));
        assert!(flags.contains(&(true, false)));
    }

    #[test]
    fn the_notice_downloads_only_an_offer_this_installation_can_install() {
        // an ordinary offer downloads from the card
        assert!(!notice_opens_window(false, false, false, true));
        // a card raised for a protected folder opens the window
        assert!(notice_opens_window(false, true, true, true));
        // a card raised before the probe found the folder protected opens
        // the window too, never the download
        assert!(notice_opens_window(false, false, true, true));
        // a downloaded update, or no offer any more, opens the window
        assert!(notice_opens_window(true, false, false, true));
        assert!(notice_opens_window(false, false, false, false));
    }
}
