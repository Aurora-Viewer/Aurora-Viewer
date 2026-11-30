//! Account binding for the friends-only sound preference.
//! The former shared value seeds each account once and remains unchanged for
//! rollback. Runtime audio controls and the mixer use the selected value.
use super::Settings;
use uuid::Uuid;

impl Settings {
    /// Preview the account-only control without saving a synthetic account or
    /// changing the user's choice, even if another preference triggers a save.
    pub(crate) fn demo_friend_sounds(&mut self) {
        self.friend_sounds_demo
            .get_or_insert((self.audio.gesture_sounds_friends_only, self.friend_sounds_account));
        self.friend_sounds_account = Some(Uuid::from_u128(u128::MAX));
        self.audio.gesture_sounds_friends_only = true;
    }

    pub(super) fn restore_friend_sounds_demo(&mut self) {
        if let Some((value, account)) = self.friend_sounds_demo.take() {
            self.audio.gesture_sounds_friends_only = value;
            self.friend_sounds_account = account;
        }
    }

    pub(crate) fn select_friend_sounds_account(&mut self, account: Uuid) {
        if account.is_nil() {
            return;
        }
        self.restore_friend_sounds_demo();
        self.remember_friend_sounds_account();
        let legacy = *self.friend_sounds_legacy.get_or_insert(self.audio.gesture_sounds_friends_only);
        self.audio.gesture_sounds_friends_only = *self.friend_sounds_accounts.entry(account).or_insert(legacy);
        self.friend_sounds_account = Some(account);
    }

    pub(crate) fn release_friend_sounds_account(&mut self) {
        self.restore_friend_sounds_demo();
        self.remember_friend_sounds_account();
        self.friend_sounds_account = None;
        if let Some(legacy) = self.friend_sounds_legacy {
            self.audio.gesture_sounds_friends_only = legacy;
        }
    }

    pub(super) fn remember_friend_sounds_account(&mut self) {
        if let Some(account) = self.friend_sounds_account {
            self.friend_sounds_accounts.insert(account, self.audio.gesture_sounds_friends_only);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn friends_sounds_debug_edits_keep_the_account_binding() {
        let account = Uuid::from_u128(1);
        let mut settings = Settings::default();
        settings.select_friend_sounds_account(account);
        super::super::registry::set(&mut settings, "audio.gesture_sounds_friends_only", true.into()).unwrap();
        assert_eq!(settings.friend_sounds_account, Some(account));
        assert_eq!(settings.to_saved().friend_sounds_accounts.get(&account), Some(&true));
        settings.demo_friend_sounds();
        super::super::registry::set(&mut settings, "show_huds", false.into()).unwrap();
        let saved = settings.to_saved();
        assert_eq!(saved.friend_sounds_accounts.get(&account), Some(&true));
        assert!(!saved.friend_sounds_accounts.contains_key(&Uuid::from_u128(u128::MAX)));
    }

    #[test]
    fn friends_sounds_demo_never_persists_its_account_or_value() {
        let mut settings = Settings::default();
        let before = serde_json::to_value(settings.to_saved()).unwrap();
        settings.demo_friend_sounds();
        assert!(settings.audio.gesture_sounds_friends_only);
        for _ in 0..2 {
            assert_eq!(serde_json::to_value(settings.to_saved()).unwrap(), before);
        }
        settings.audio.gesture_sounds_friends_only = false;
        assert_eq!(serde_json::to_value(settings.to_saved()).unwrap(), before);
        settings.release_friend_sounds_account();
        assert_eq!(serde_json::to_value(settings.to_saved()).unwrap(), before);
    }

    #[test]
    fn friends_sounds_seed_once_isolate_accounts_and_survive_restart() {
        let (a, b, c) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        let mut settings = Settings::default();
        settings.audio.gesture_sounds_friends_only = true;
        settings.select_friend_sounds_account(a);
        settings.audio.gesture_sounds_friends_only = false;
        settings.select_friend_sounds_account(b);
        assert!(settings.audio.gesture_sounds_friends_only);
        settings.select_friend_sounds_account(a);
        assert!(!settings.audio.gesture_sounds_friends_only);
        let saved = settings.to_saved();
        assert!(
            saved.audio.gesture_sounds_friends_only,
            "old builds retain the original shared setting"
        );
        let mut restored: Settings = serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        restored.select_friend_sounds_account(a);
        assert!(!restored.audio.gesture_sounds_friends_only);
        restored.select_friend_sounds_account(c);
        assert!(
            restored.audio.gesture_sounds_friends_only,
            "new accounts use the original value, not A's"
        );
        restored.release_friend_sounds_account();
        restored.select_friend_sounds_account(a);
        assert!(!restored.audio.gesture_sounds_friends_only);
    }

    #[test]
    fn friends_sounds_backup_rebinds_and_reset_affects_only_the_active_account() {
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let mut settings = Settings::default();
        settings.select_friend_sounds_account(a);
        settings.audio.gesture_sounds_friends_only = true;
        settings.select_friend_sounds_account(b);
        settings.audio.gesture_sounds_friends_only = true;
        let backup = crate::settings::backup::Backup::new(&settings, None);
        settings.audio.gesture_sounds_friends_only = false;
        let mut restored = backup.settings(&settings).unwrap();
        assert_eq!(restored.friend_sounds_account, Some(b));
        assert!(restored.audio.gesture_sounds_friends_only);
        restored.reset_keeping_account();
        assert!(!restored.audio.gesture_sounds_friends_only);
        restored.select_friend_sounds_account(a);
        assert!(restored.audio.gesture_sounds_friends_only);
        restored.select_friend_sounds_account(b);
        assert!(!restored.audio.gesture_sounds_friends_only);
    }
}
