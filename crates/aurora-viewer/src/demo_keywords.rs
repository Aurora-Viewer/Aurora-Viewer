//! AURORA_DEMO_KEYWORDS: keyword alerts on for the run (never saved), with
//! two keywords, their colour and their sound; then a line of nearby chat,
//! a private message, a group chat line, an object's message and an
//! object's nearby chat line holding a keyword arrive one second apart, and
//! a line without one. Each keyword line is coloured, plays the sound and,
//! with the system notifications on, is told as a "Keyword alert". `prefs`
//! keeps the settings of the preferences (to try them by hand) and sends the
//! same lines again every `PERIOD` frames. `sets` puts the two residents in
//! a contact set that colours their chat (#3879): the keyword lines still
//! take the keyword colour, the line without one the set's. `quiet` turns
//! on "Compact messages that do not come from a person" for the run (#741)
//! and its "Keyword alerts for compact messages too" off, whatever
//! Preferences saved: the objects' keyword lines are coloured but silent;
//! `quiet-alerts` turns that second option on, and they sound (#6291).

use crate::keywords::KeywordSettings;
use aurora_net::{ChatMessage, ChatSourceType, ChatType, InstantMessage, NetEvent};
use uuid::Uuid;

/// Frames between two rounds of lines in `prefs`.
const PERIOD: u64 = 1200;

fn mode() -> Option<String> {
    std::env::var("AURORA_DEMO_KEYWORDS").ok()
}

/// The scenario is asked.
pub fn active() -> bool {
    mode().is_some()
}

/// `quiet` or `quiet-alerts`: the lines no person sent are compact and
/// quiet for the run.
pub fn quiet() -> bool {
    matches!(mode().as_deref(), Some("quiet" | "quiet-alerts"))
}

/// "Keyword alerts for compact messages too" for the run (#6291): off with
/// `quiet`, on with `quiet-alerts`, whatever Preferences saved (so their
/// log counts compare the same on every PC), nothing saved; `saved` in the
/// other modes, `prefs` included.
pub fn compact_keyword_alerts(saved: bool) -> bool {
    compact_keyword_alerts_in(mode().as_deref(), saved)
}

fn compact_keyword_alerts_in(mode: Option<&str>, saved: bool) -> bool {
    match mode {
        Some("quiet") => false,
        Some("quiet-alerts") => true,
        _ => saved,
    }
}

/// The settings of the run, unless `prefs` keeps the preferences'.
pub fn settings() -> Option<KeywordSettings> {
    mode().filter(|m| m != "prefs").map(|_| KeywordSettings {
        on: true,
        in_chat: true,
        in_im: true,
        words: aurora_i18n::tr!("demo-keywords-words").to_owned(),
        change_color: true,
        play_sound: true,
        ..Default::default()
    })
}

/// `sets`: Tess and Nova in a contact set that colours their chat text, in
/// memory only (the demo account's file stays as it was).
pub fn seed(world: &mut crate::world::World) {
    if mode().as_deref() != Some("sets") {
        return;
    }
    let sets = &mut world.contact_sets;
    sets.keep_in_memory();
    let name = aurora_i18n::tr!("demo-family");
    sets.add_set(name);
    sets.set_color(name, [0.2, 0.8, 0.5, 1.0]);
    sets.add_to_set(&[super::DEMO_TESS, super::DEMO_NOVA], name, |_| true);
    sets.set_visuals(
        name,
        crate::world::contact_sets::Visuals {
            chat_text: true,
            ..Default::default()
        },
    );
}

const OBJECT: Uuid = Uuid::from_u128(0x0E1C_0000_0000_0000_0000_0000_0000_0001);

fn im(agent: Uuid, from: Uuid, name: &str, dialog: u8, session: Uuid, text: &str, bucket: &[u8]) -> NetEvent {
    NetEvent::InstantMessage(InstantMessage {
        from_agent_id: from,
        from_name: name.into(),
        to_agent_id: agent,
        dialog,
        session_id: session,
        message: text.into(),
        offline: false,
        from_group: false,
        binary_bucket: bucket.to_vec(),
        timestamp: 0,
    })
}

fn said(text: &str) -> NetEvent {
    NetEvent::Chat(ChatMessage {
        from_name: "Tess Touch".into(),
        source_id: super::DEMO_TESS,
        owner_id: super::DEMO_TESS,
        source_type: ChatSourceType::Agent,
        chat_type: ChatType::Normal,
        region: Some(crate::demo::HANDLE),
        position: glam::Vec3::new(130.0, 130.0, 22.0),
        message: text.into(),
    })
}

/// The events of `frame` (after the loading fade).
pub fn events(frame: u64, agent: Uuid) -> Vec<NetEvent> {
    use super::{DEMO_GROUP1, DEMO_NOVA, DEMO_TESS};
    let frame = if frame > 700 && mode().as_deref() == Some("prefs") {
        700 + (frame - 700) % PERIOD
    } else {
        frame
    };
    let event = match frame {
        700 => said(aurora_i18n::tr!("demo-keywords-nearby")),
        760 => im(
            agent,
            DEMO_NOVA,
            "Nova Exemple",
            0,
            Uuid::nil(),
            aurora_i18n::tr!("demo-keywords-im"),
            b"",
        ),
        820 => im(
            agent,
            DEMO_TESS,
            "Tess Touch",
            17,
            DEMO_GROUP1,
            aurora_i18n::tr!("demo-keywords-group"),
            b"Aurora Builders\0",
        ),
        880 => {
            let location = format!("{}/128/128/25\0", aurora_i18n::tr!("common-aurora-demo"));
            im(
                agent,
                agent,
                aurora_i18n::tr!("demo-keywords-object-name"),
                19,
                OBJECT,
                aurora_i18n::tr!("demo-keywords-object"),
                location.as_bytes(),
            )
        }
        // an object's nearby chat line (#6291)
        910 => NetEvent::Chat(ChatMessage {
            from_name: aurora_i18n::tr!("demo-keywords-object-name").into(),
            source_id: OBJECT,
            owner_id: agent,
            source_type: ChatSourceType::Object,
            chat_type: ChatType::Normal,
            region: Some(crate::demo::HANDLE),
            position: glam::Vec3::new(128.0, 128.0, 25.0),
            message: aurora_i18n::tr!("demo-keywords-object").into(),
        }),
        940 => said(aurora_i18n::tr!("demo-keywords-plain")),
        _ => return Vec::new(),
    };
    vec![event]
}

#[cfg(test)]
mod tests {
    use super::compact_keyword_alerts_in;

    /// #6291: `quiet` and `quiet-alerts` decide the keyword option for the
    /// run whatever Preferences saved; the other modes keep the saved one.
    #[test]
    fn the_quiet_modes_decide_the_keyword_option_whatever_was_saved() {
        for saved in [false, true] {
            assert!(!compact_keyword_alerts_in(Some("quiet"), saved), "quiet, saved {saved}");
            assert!(
                compact_keyword_alerts_in(Some("quiet-alerts"), saved),
                "quiet-alerts, saved {saved}"
            );
            for mode in [None, Some("1"), Some("sets"), Some("prefs")] {
                assert_eq!(compact_keyword_alerts_in(mode, saved), saved, "{mode:?}, saved {saved}");
            }
        }
    }
}
