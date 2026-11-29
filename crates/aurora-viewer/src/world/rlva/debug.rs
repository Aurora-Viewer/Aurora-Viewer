// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/rlvextensions.cpp
//     Copyright (c) 2009-2011, Kitty Barnett
//     originally LGPL 2.1 only
//   newview/rlvhandler.cpp
//     Copyright (c) 2009-2018, Kitty Barnett
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Allowlisted debug writes from RlvExtGetSet (rlvextensions.cpp, originally
//! LGPL 2.1). Overrides stay session-local and respect other issuers' locks.
use super::{Command, Rlva};
use uuid::Uuid;

impl Rlva {
    pub fn debug_force(&mut self, actor: Uuid, command: &Command) -> bool {
        if !matches!(
            command.behaviour.as_str(),
            "setdebug_avatarsex" | "setdebug_renderresolutiondivisor"
        ) {
            return false;
        }
        if !self.enabled() || command.param != super::Param::Force || self.has_except("setdebug", actor) {
            return true;
        }
        // RlvExtGetSet::onSetPseudoDebug keeps the text LLStringUtil::
        // convertToBOOL accepted; onSetDebug writes the U32 setting
        // convertToU32 read (rlvextensions.cpp). Anything else fails and
        // changes nothing.
        match command.behaviour.as_str() {
            "setdebug_avatarsex" => {
                if super::numeric::convert_to_bool(&command.option).is_some() {
                    self.pseudo_sex = Some(command.option.clone());
                }
            }
            _ => {
                if let Some(value) = super::numeric::convert_to_u32(&command.option) {
                    self.resolution_divisor = Some(value);
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rlva_avatar_sex_pseudo_debug_retains_the_original_boolean_text() {
        let mut r = Rlva::default();
        r.configure(true);
        for text in ["true", "false", "1", "0"] {
            r.debug_force(
                Uuid::from_u128(1),
                &Command::parse(&format!("setdebug_avatarsex:{text}=force")).unwrap(),
            );
            assert_eq!(r.pseudo_sex.as_deref(), Some(text));
        }
        r.debug_force(Uuid::from_u128(1), &Command::parse("setdebug_avatarsex:default=force").unwrap());
        assert_eq!(r.pseudo_sex.as_deref(), Some("0"), "default is not a valid pseudo boolean");
        r.configure(false);
        assert!(r.pseudo_sex.is_none());
    }

    #[test]
    fn rlva_no_set_environment_preference_blocks_only_the_reference_lock_commands() {
        use aurora_net::{ChatMessage, ChatSourceType, ChatType};
        let mut r = Rlva::default();
        r.configure(true);
        r.preferences.allow_environment_locks = false;
        let mut chat = ChatMessage {
            from_name: "Controller".into(),
            source_id: Uuid::from_u128(1),
            owner_id: Uuid::from_u128(2),
            source_type: ChatSourceType::Object,
            chat_type: ChatType::OwnerSay,
            region: None,
            position: glam::Vec3::ZERO,
            message: "@setenv=n,setenv_daytime:0.5=force,getenv_daytime=123,getcommand:setenv;add=123".into(),
        };
        assert!(r.receive(&chat));
        assert!(!r.has("setenv"));
        // (@getcommand waits behind them, so that the replies keep their order)
        assert_eq!(r.pending.len(), 3, "environment forces and replies remain available");
        assert_eq!(r.pending[2].1.behaviour, "getcommand");
        assert_eq!(
            super::super::command_list_with("setenv;add", &r.preferences),
            "setenv",
            "discovery retains disabled commands, as the native dictionary does"
        );
        r.preferences.allow_environment_locks = true;
        chat.message = "@setenv=n".into();
        r.receive(&chat);
        assert!(r.has("setenv"));
        r.preferences.allow_environment_locks = false;
        chat.message = "@setenv=y".into();
        r.receive(&chat);
        assert!(r.has("setenv"), "the compatibility option disables both add and remove processing");
        chat.message = "@clear".into();
        r.receive(&chat);
        assert!(!r.has("setenv"));
    }
}
