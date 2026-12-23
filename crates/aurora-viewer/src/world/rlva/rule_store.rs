// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/rlvhelper.cpp
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
//   [Firestorm] newview/rlvhandler.cpp
//     Copyright (c) 2009-2018, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Per-issuer ordering and duplicate handling follow Firestorm's
//! RlvObject::addCommand and removeCommand (indra/newview/rlvhelper.cpp)
//! and RlvHandler::processCommand (rlvhandler.cpp), originally LGPL 2.1.
//! All indexes for one rule revision. A queued command shares this
//! immutable revision until its last reader is gone. Revisions and their
//! indexes share each rule, so its text is stored once.
use std::sync::Arc;

use super::{BTreeMap, BTreeSet, MAX_ISSUERS, MAX_RULES, Rule, Uuid, diagnostics::Outcome};

#[derive(Debug, Default, Clone)]
pub(super) struct RuleStore {
    pub(super) revision: u64,
    pub(super) rules: BTreeMap<Uuid, BTreeSet<Arc<Rule>>>,
    pub(super) issued: BTreeMap<Uuid, Vec<Arc<Rule>>>,
    pub(super) issued_order: Vec<(Uuid, Arc<Rule>)>,
}

impl RuleStore {
    pub(super) fn empty_after(revision: u64) -> Self {
        Self {
            revision: revision.wrapping_add(1),
            ..Self::default()
        }
    }
    // Reject no-ops before detaching the live revision from queued readers.
    pub(super) fn add(live: &mut Arc<Self>, source: Uuid, rule: Rule) -> Outcome {
        if let Some(active) = live.rules.get(&source) {
            if active.contains(&rule) {
                return Outcome::Duplicate;
            }
            if active.len() >= MAX_RULES {
                return Outcome::Rejected;
            }
        } else if live.rules.len() >= MAX_ISSUERS {
            return Outcome::Rejected;
        }
        let rule = Arc::new(rule);
        let store = Arc::make_mut(live);
        let active = store.rules.entry(source).or_default();
        active.insert(rule.clone());
        store.issued_order.push((source, rule.clone()));
        store.issued.entry(source).or_default().push(rule);
        store.revision = store.revision.wrapping_add(1);
        Outcome::Processed
    }
    pub(super) fn remove(live: &mut Arc<Self>, source: Uuid, remove: impl Fn(&Rule) -> bool) -> bool {
        if !live.rules.get(&source).is_some_and(|active| active.iter().any(|rule| remove(rule))) {
            return false;
        }
        let store = Arc::make_mut(live);
        let active = store.rules.get_mut(&source).expect("matched issuer");
        active.retain(|rule| !remove(rule));
        store.issued_order.retain(|(id, rule)| *id != source || active.contains(rule));
        if active.is_empty() {
            store.issued.remove(&source);
            store.rules.remove(&source);
        } else if let Some(order) = store.issued.get_mut(&source) {
            order.retain(|rule| active.contains(rule));
        }
        store.revision = store.revision.wrapping_add(1);
        true
    }
}
