// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llstartup.cpp, newview/llstartup.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/rlvcommon.cpp
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
//   newview/rlvhandler.cpp, newview/rlvhandler.h
//     Copyright (c) 2009-2018, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! RLVa's global switch: whether RLVa runs in this login session,
//! apart from the saved preference. Port of RlvHandler::setEnabled and
//! canEnable (indra/newview/rlvhandler.cpp), its call at
//! STATE_LOGIN_CLEANUP (LLStartUp::idle_startup, indra/newview/llstartup.cpp)
//! and RlvSettings::onChangedSettingMain (indra/newview/rlvcommon.cpp),
//! originally LGPL 2.1, Kitty Barnett.
//!
//! Aurora samples the preference once per login (#5936). Unlike Firestorm's
//! process-wide switch, both changes take effect at the next login. Objects
//! keep their restrictions throughout the current session (#1866).

/// What a change of the preference does (GenericAlert with
/// RLVaToggleMessageLogin or RLVaToggleMessageRestart).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    /// "RLVa has been enabled (no restart required)".
    EnabledNow,
    /// "RLVa has been disabled (no restart required)".
    DisabledNow,
    /// "RLVa will be enabled the next time you log in".
    EnabledNextLogin,
    /// "RLVa will be disabled the next time you log in".
    DisabledNextLogin,
}

impl Notice {
    /// The alert's text. The instant changes happen on the login screen
    /// only, which shows no alerts: the Preferences page shows the switch.
    pub fn text(self) -> Option<&'static str> {
        match self {
            Self::EnabledNow | Self::DisabledNow => None,
            Self::EnabledNextLogin => Some(aurora_i18n::tr!("rlva-toggle-enabled-next-login")),
            Self::DisabledNextLogin => Some(aurora_i18n::tr!("rlva-toggle-disabled-next-login")),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Switch {
    running: bool,
    /// The preference as last seen, to show the alert once per change.
    seen: bool,
    /// `can_enable` of the last frame: its end is a login starting.
    could_enable: bool,
}

impl Switch {
    /// The start of the viewer, on the login screen: RLVa does not run yet.
    pub fn new(saved: bool) -> Self {
        Self {
            running: false,
            seen: saved,
            could_enable: true,
        }
    }

    /// RlvHandler::isEnabled.
    pub fn running(&self) -> bool {
        self.running
    }

    /// Sample before choosing the start location. The next frame must not
    /// sample again if the preference changed while login was in progress.
    pub fn login_starts(&mut self, saved: bool) {
        self.running = saved;
        self.could_enable = false;
    }

    /// The preference, every frame. `can_enable` is RlvHandler::canEnable:
    /// the login screen, before a login starts. Leaving it starts RLVa (a
    /// login, or the demo's world); a change shows its alert once, like the
    /// setting's signal.
    pub fn follow(&mut self, saved: bool, can_enable: bool) -> Option<Notice> {
        if can_enable {
            self.running = false;
        } else if self.could_enable {
            self.login_starts(saved);
        }
        self.could_enable = can_enable;
        if saved == self.seen {
            return None;
        }
        self.seen = saved;
        Some(match (saved, can_enable || saved == self.running) {
            (true, true) => Notice::EnabledNow,
            (false, true) => Notice::DisabledNow,
            (true, false) => Notice::EnabledNextLogin,
            (false, false) => Notice::DisabledNextLogin,
        })
    }

    /// No pending change on the login screen or after undoing a toggle.
    pub fn waiting(&self, saved: bool, can_enable: bool) -> bool {
        !can_enable && saved != self.running
    }

    /// A demo scenario starts or stops RLVa in the session, with the
    /// preference set to match: it stands for the next login.
    pub fn demo_set(&mut self, on: bool) {
        self.running = on;
        self.seen = on;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rlva_starts_when_a_login_starts_with_the_preference_on() {
        let mut on = Switch::new(true);
        assert!(!on.running(), "the login screen: RLVa has not started");
        assert_eq!(on.follow(true, true), None);
        assert!(!on.running());
        // the login button pressed
        assert_eq!(on.follow(true, false), None);
        assert!(on.running());

        let mut off = Switch::new(false);
        assert_eq!(off.follow(false, false), None);
        assert!(!off.running());
    }

    #[test]
    fn the_login_screen_follows_the_preference_both_ways() {
        let mut switch = Switch::new(true);
        assert_eq!(switch.follow(false, true), Some(Notice::DisabledNow));
        assert!(!switch.waiting(false, true));
        assert_eq!(switch.follow(true, true), Some(Notice::EnabledNow));
        assert_eq!(switch.follow(false, true), Some(Notice::DisabledNow));
        // the login runs without RLVa
        switch.follow(false, false);
        assert!(!switch.running());
    }

    #[test]
    fn turning_rlva_off_waits_for_the_next_login() {
        let mut switch = Switch::new(true);
        switch.follow(true, false);
        assert!(switch.running());
        assert_eq!(switch.follow(false, false), Some(Notice::DisabledNextLogin));
        assert!(switch.running());
        assert!(switch.waiting(false, false));
        // once per change
        assert_eq!(switch.follow(false, false), None);
        // Logout ends the session. The next login stays disabled.
        assert_eq!(switch.follow(false, true), None);
        assert!(!switch.running());
        assert!(!switch.waiting(false, true));
        switch.login_starts(false);
        switch.follow(false, false);
        assert!(!switch.running());
    }

    #[test]
    fn rlva_login_samples_once_even_without_an_intervening_login_frame() {
        let mut switch = Switch::new(true);
        switch.login_starts(true);
        assert_eq!(switch.follow(false, false), Some(Notice::DisabledNextLogin));
        assert!(switch.running());
        assert_eq!(switch.follow(true, false).unwrap().text(), None);
        assert!(!switch.waiting(true, false));
        switch.login_starts(false);
        assert!(!switch.running());
        switch.follow(false, false);
        assert!(!switch.running());
    }

    #[test]
    fn turning_rlva_on_in_a_session_waits_for_the_next_login() {
        let mut switch = Switch::new(false);
        switch.follow(false, false);
        assert_eq!(switch.follow(true, false), Some(Notice::EnabledNextLogin));
        assert!(!switch.running());
        assert!(switch.waiting(true, false));
        // logged out, then in again: the new login starts it
        switch.follow(true, true);
        assert!(!switch.waiting(true, true));
        switch.follow(true, false);
        assert!(switch.running());
    }

    #[test]
    fn a_demo_sets_the_state_without_an_alert() {
        let mut switch = Switch::new(false);
        switch.follow(false, false);
        switch.demo_set(true);
        assert!(switch.running());
        assert_eq!(switch.follow(true, false), None);
        switch.demo_set(false);
        assert!(!switch.running());
        assert_eq!(switch.follow(false, false), None);
    }
}
