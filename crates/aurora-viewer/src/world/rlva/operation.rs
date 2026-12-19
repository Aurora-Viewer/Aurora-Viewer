// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/rlvhelper.cpp
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Session decisions own their effects. No viewer borrow crosses execution.
use super::{Rlva, Uuid, diagnostics::Outcome, effects::Alpha};
use std::time::Instant;

pub(super) enum Operation {
    Reply { channel: i32, text: String },
    SetAlpha { issuer: Uuid, value: Alpha, now: Instant },
}

pub(super) enum Decision {
    Emit(Operation),
}

impl Rlva {
    pub(super) fn decide_alpha(&self, issuer: Uuid, option: &str, now: Instant) -> Result<Decision, &'static str> {
        if !self
            .view()
            .rules
            .get(&issuer)
            .is_some_and(|rules| rules.iter().any(|rule| rule.behaviour == "setoverlay" && rule.option.is_empty()))
        {
            return Err("base behaviour not held");
        }
        match Alpha::parse(option) {
            Some(value) => Ok(Decision::Emit(Operation::SetAlpha { issuer, value, now })),
            None => Err("invalid option"),
        }
    }

    pub(super) fn execute(&mut self, decision: Decision, behaviour: &str) -> Outcome {
        match decision {
            Decision::Emit(Operation::SetAlpha { issuer, value, now }) => self.visuals.set_alpha(issuer, value, now),
            // Capacity drops remain silent. They never rewrite a receipt.
            Decision::Emit(Operation::Reply { channel, text }) => self.reply(channel, behaviour, text),
        }
        Outcome::Processed
    }

    pub(super) fn publish_inline(&mut self, channel: i32, behaviour: &str, text: String) {
        self.execute(Decision::Emit(Operation::Reply { channel, text }), behaviour);
    }
}
