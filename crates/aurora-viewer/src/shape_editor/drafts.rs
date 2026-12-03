//! The Shape Studio's local drafts ("save draft"): an unsaved edit of the
//! worn shape kept on this computer, per account, never uploaded, to be
//! loaded again later. Aurora's own (the user's request for the Studio):
//! the shape on the grid changes only through Save / Save As.
//!
//! One small JSON file per account (`<account>/shape_drafts.json`): read
//! when the Studio opens, written on a background thread after each change.

use super::Draft;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// How many drafts are kept (the oldest goes first).
pub const MAX_DRAFTS: usize = 30;

/// One saved draft: the shape it was made from and its slider weights.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedDraft {
    /// "<shape name> · <date time>".
    pub name: String,
    /// The inventory item of the shape it was made from (local only).
    pub item: Uuid,
    pub shape: String,
    /// Seconds since 1970 (UTC).
    pub saved: i64,
    /// The name the user gave it (Rename); none: the shape's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub params: BTreeMap<i32, f32>,
    /// The Advanced Deformation values of the draft, when it has some: a
    /// draft made instead of paying for the deformer keeps them, to buy
    /// later (local only, like the rest of the draft).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advanced: Option<AdvancedDraft>,
}

/// The Advanced Deformation part of a draft: its values and its On / Off.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AdvancedDraft {
    pub values: super::deform::Values,
    pub enabled: bool,
}

#[derive(Default)]
pub struct Drafts {
    path: Option<PathBuf>,
    pub list: Vec<SavedDraft>,
    /// The number of the last write asked for: a write that is no longer
    /// the last when its turn comes is skipped, its successor holds newer
    /// content.
    last_write: Arc<AtomicU64>,
    /// The writes take turns, so the file never ends up with an older list.
    io: Arc<Mutex<()>>,
}

/// The draft's name: the shape's name and the local time.
pub fn draft_name(shape: &str, saved: i64) -> String {
    format!("{shape} · {}", when(saved))
}

/// The local date and time a draft was made, as the Drafts menu shows it.
pub fn when(saved: i64) -> String {
    chrono::DateTime::from_timestamp(saved, 0)
        .map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

impl SavedDraft {
    /// The name the menu lists: the user's, else the shape's.
    pub fn title(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.shape)
    }
}

impl Drafts {
    /// The drafts of the file at `path` (none: kept in memory only, the
    /// demo's).
    pub fn open(path: Option<PathBuf>) -> Drafts {
        let list = path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|bytes| match serde_json::from_slice::<Vec<SavedDraft>>(&bytes) {
                Ok(list) => Some(list),
                Err(e) => {
                    log::warn!("shape drafts: unreadable file ({e})");
                    None
                }
            })
            .unwrap_or_default();
        Drafts {
            path,
            list,
            ..Default::default()
        }
    }

    /// The edited shape of `draft` as a new draft (newest first), with its
    /// Advanced Deformation values when there are some.
    pub fn save(&mut self, draft: &Draft, advanced: Option<AdvancedDraft>, saved: i64) -> &SavedDraft {
        let entry = SavedDraft {
            name: draft_name(&draft.item.name, saved),
            item: draft.item.id,
            shape: draft.item.name.clone(),
            saved,
            label: None,
            params: draft.edited.params.clone(),
            advanced,
        };
        self.list.insert(0, entry);
        self.list.truncate(MAX_DRAFTS);
        self.write();
        &self.list[0]
    }

    pub fn delete(&mut self, index: usize) {
        if index < self.list.len() {
            self.list.remove(index);
            self.write();
        }
    }

    /// Gives a draft its own name (an empty one goes back to the shape's);
    /// its date stays.
    pub fn rename(&mut self, index: usize, label: &str) {
        let Some(entry) = self.list.get_mut(index) else {
            return;
        };
        let label = label.trim();
        entry.label = (!label.is_empty()).then(|| label.to_owned());
        entry.name = draft_name(entry.title(), entry.saved);
        self.write();
    }

    /// The newest draft made from this shape item.
    pub fn latest_for(&self, item: Uuid) -> Option<usize> {
        self.list.iter().position(|d| d.item == item)
    }

    fn write(&self) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let Ok(text) = serde_json::to_vec_pretty(&self.list) else {
            return;
        };
        let ticket = self.last_write.fetch_add(1, Ordering::Relaxed) + 1;
        let last_write = self.last_write.clone();
        let io = self.io.clone();
        std::thread::spawn(move || {
            let _turn = io.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if last_write.load(Ordering::Relaxed) != ticket {
                return;
            }
            if let Some(dir) = path.parent()
                && let Err(e) = std::fs::create_dir_all(dir)
            {
                log::warn!("shape drafts: {e}");
                return;
            }
            // written beside the file then renamed over it: a crash never
            // leaves half a list
            let temporary = path.with_extension("json.tmp");
            if let Err(e) = std::fs::write(&temporary, text).and_then(|()| std::fs::rename(&temporary, &path)) {
                log::warn!("shape drafts: not saved ({e})");
            }
        });
    }
}

/// A saved draft's weights into the edited shape: the shape's own
/// parameters only (nothing else of the wearable changes).
pub fn apply(saved: &SavedDraft, draft: &mut Draft) {
    for param in super::catalog::PARAMS {
        if let Some(v) = saved.params.get(&param.id) {
            draft.set(param, *v);
        }
    }
    if let Some(male) = saved.params.get(&80) {
        draft.edited.params.insert(80, if *male > 0.5 { 1.0 } else { 0.0 });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draft_is_saved_listed_loaded_and_deleted_without_touching_the_saved_shape() {
        let (_, mut state) = crate::shape_editor::tests::fixture();
        let dir = std::env::temp_dir().join(format!("aurora-shape-drafts-{}", Uuid::new_v4()));
        let path = dir.join("shape_drafts.json");
        let mut drafts = Drafts::open(Some(path.clone()));
        assert!(drafts.list.is_empty());
        let height = crate::shape_editor::catalog::PARAMS.iter().find(|p| p.id == 33).expect("height");
        let draft = state.draft.as_mut().expect("draft");
        draft.set(height, 1.5);
        let name = drafts.save(draft, None, 1_800_000_000).name.clone();
        assert!(name.starts_with(&draft.item.name) && name.contains(" · "));
        assert_eq!(drafts.latest_for(draft.item.id), Some(0));
        // back to the saved shape, then the draft again
        draft.edited = draft.original.clone();
        apply(&drafts.list[0], draft);
        assert_eq!(draft.value(height), 1.5);
        assert!(draft.original.params.get(&33) != Some(&1.5), "the saved shape is not changed");
        // written on a thread: wait for the file
        for _ in 0..200 {
            if Drafts::open(Some(path.clone())).list.len() == 1 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(Drafts::open(Some(path.clone())).list, drafts.list);
        // renamed: its own name, the same date and weights; empty goes back
        drafts.rename(0, "  Summer look ");
        assert_eq!(drafts.list[0].title(), "Summer look");
        assert!(drafts.list[0].name.starts_with("Summer look · ") && drafts.list[0].name.ends_with(&when(1_800_000_000)));
        assert_eq!(drafts.list[0].params.get(&33), Some(&1.5));
        drafts.rename(0, " ");
        assert_eq!(drafts.list[0].title(), draft.item.name);
        drafts.rename(5, "nothing there");
        // a file written before names existed still loads
        let old: Vec<SavedDraft> =
            serde_json::from_str(r#"[{"name":"a · b","item":"00000000-0000-0000-0000-000000000000","shape":"a","saved":1,"params":{}}]"#)
                .expect("old file");
        assert_eq!(old[0].title(), "a");
        drafts.delete(0);
        assert!(drafts.list.is_empty());
        // at most MAX_DRAFTS, newest first
        let mut memory = Drafts::open(None);
        for k in 0..(MAX_DRAFTS + 5) {
            memory.save(draft, None, k as i64);
        }
        assert_eq!(memory.list.len(), MAX_DRAFTS);
        assert_eq!(memory.list[0].saved, (MAX_DRAFTS + 4) as i64);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The fee declined with "Save as a draft": the Advanced values travel
    /// with the draft and come back, as one undo step; a draft without any
    /// sets them back to neutral, as it was saved; an older file without
    /// them still loads.
    #[test]
    fn a_draft_keeps_the_advanced_values_to_buy_later() {
        use crate::shape_editor::deform::session::Session;
        let (_, mut state) = crate::shape_editor::tests::fixture();
        let draft = state.draft.as_mut().expect("draft");
        let mut session = Session::default();
        assert!(session.draft_part().is_none(), "locked: nothing to keep");
        session.store.unlocked = true;
        assert!(session.draft_part().is_none(), "neutral: nothing to keep");
        session.values.set("arm_length", 0, 40.0, true);
        session.enabled = false;
        let part = session.draft_part().expect("values set");
        assert!(!part.enabled && part.values.value("arm_length", 0) == 40.0);
        let mut memory = Drafts::open(None);
        memory.save(draft, Some(part), 1);
        let json = serde_json::to_string(&memory.list).expect("json");
        let back: Vec<SavedDraft> = serde_json::from_str(&json).expect("read back");
        assert_eq!(back, memory.list);
        // another session: the draft brings the values and Off back
        let mut other = Session::default();
        other.enabled = true;
        let step = crate::shape_editor::studio::next_step();
        assert!(other.load_draft(step, back[0].advanced.as_ref()));
        assert_eq!(other.values.value("arm_length", 0), 40.0);
        assert!(!other.enabled);
        assert!(other.undo(), "loading is one undo step");
        assert!(other.values.is_neutral());
        // a draft without Advanced values: neutral, as it was saved
        other.values.set("leg_length", 0, 10.0, true);
        assert!(other.load_draft(step + 1, None));
        assert!(other.values.is_neutral());
        assert!(!other.load_draft(step + 2, None), "already neutral");
        // an older file (no "advanced") still loads
        let old: Vec<SavedDraft> =
            serde_json::from_str(r#"[{"name":"a · b","item":"00000000-0000-0000-0000-000000000000","shape":"a","saved":1,"params":{}}]"#)
                .expect("old file");
        assert!(old[0].advanced.is_none());
    }
}
