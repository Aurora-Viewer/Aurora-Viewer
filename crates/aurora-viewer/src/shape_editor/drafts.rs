//! The Shape Studio's local drafts ("save draft"): an unsaved edit of the
//! worn shape kept on this computer, per account, never uploaded, to be
//! loaded again later. Aurora's own (the user's request for the Studio):
//! the shape on the grid changes only through Save / Save As.
//!
//! One small JSON file per account (`<account>/shape_drafts.json`): read
//! when the Studio opens, written after each change on the viewer's save
//! queue (`saves`, waited for when the viewer closes).

use super::Draft;
use crate::atomic_file::Published;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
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
}

#[derive(Default)]
pub struct Drafts {
    path: Option<PathBuf>,
    pub list: Vec<SavedDraft>,
    /// A write failed and the Studio has not said so yet.
    failed: Arc<AtomicBool>,
    /// The file is there but could be neither read nor set aside: nothing is
    /// written over it.
    keep_file: bool,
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
        let mut drafts = Drafts {
            path,
            ..Default::default()
        };
        let Some(path) = drafts.path.clone() else {
            return drafts;
        };
        // (the Studio opened again: its last write may still be under way)
        crate::saves::wait_for(&path, crate::saves::BEFORE_READ);
        match crate::atomic_file::read_published(&path) {
            Published::Absent => {}
            Published::Bytes(bytes) => match serde_json::from_slice::<Vec<SavedDraft>>(&bytes) {
                Ok(list) => drafts.list = list,
                Err(e) => {
                    // kept beside: the next save must not write over it
                    let aside = path.with_extension(format!("json.unreadable-{}", chrono::Utc::now().timestamp()));
                    log::warn!("shape drafts: unreadable file ({e}), set aside");
                    if let Err(e) = std::fs::rename(&path, aside) {
                        log::warn!("shape drafts: not set aside ({e})");
                        drafts.keep_file = true;
                    }
                }
            },
            Published::Refused(e) => {
                log::warn!("shape drafts: not read ({e})");
                drafts.keep_file = true;
            }
        }
        drafts
    }

    /// The edited shape of `draft` as a new draft (newest first).
    pub fn save(&mut self, draft: &Draft, saved: i64) -> &SavedDraft {
        let entry = SavedDraft {
            name: draft_name(&draft.item.name, saved),
            item: draft.item.id,
            shape: draft.item.name.clone(),
            saved,
            label: None,
            params: draft.edited.params.clone(),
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

    /// Whether a write failed since the last call.
    pub fn take_failure(&self) -> bool {
        self.failed.swap(false, Ordering::Relaxed)
    }

    fn write(&self) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let failed = self.failed.clone();
        let text = match serde_json::to_vec_pretty(&self.list) {
            Ok(text) if !self.keep_file => text,
            _ => {
                failed.store(true, Ordering::Relaxed);
                return;
            }
        };
        crate::saves::replace(path.clone(), move || {
            let written = path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| crate::atomic_file::write(&path, &text));
            if let Err(e) = written {
                log::warn!("shape drafts: not saved ({e})");
                failed.store(true, Ordering::Relaxed);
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
        let name = drafts.save(draft, 1_800_000_000).name.clone();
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
            memory.save(draft, k as i64);
        }
        assert_eq!(memory.list.len(), MAX_DRAFTS);
        assert_eq!(memory.list[0].saved, (MAX_DRAFTS + 4) as i64);
        let _ = crate::saves::wait_for(&path, std::time::Duration::from_secs(5));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_unreadable_file_is_kept_and_a_failed_write_is_reported() {
        let (_, state) = crate::shape_editor::tests::fixture();
        let draft = state.draft.as_ref().expect("draft");
        let dir = std::env::temp_dir().join(format!("aurora-shape-drafts-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("folder");
        let path = dir.join("shape_drafts.json");
        std::fs::write(&path, b"not json").expect("file");
        let mut drafts = Drafts::open(Some(path.clone()));
        assert!(drafts.list.is_empty());
        drafts.save(draft, 1);
        assert!(crate::saves::wait_for(&path, std::time::Duration::from_secs(5)));
        assert!(!drafts.take_failure());
        let kept = std::fs::read_dir(&dir)
            .expect("folder")
            .flatten()
            .find(|e| e.file_name().to_string_lossy().contains("unreadable"))
            .expect("the old file is kept");
        assert_eq!(std::fs::read(kept.path()).expect("kept"), b"not json");
        assert_eq!(Drafts::open(Some(path)).list.len(), 1);
        // a folder that cannot be made: the write fails and says so once
        let blocked = dir.join("a file");
        std::fs::write(&blocked, b"x").expect("file");
        let under = blocked.join("shape_drafts.json");
        let mut drafts = Drafts::open(Some(under.clone()));
        drafts.save(draft, 1);
        assert!(crate::saves::wait_for(&under, std::time::Duration::from_secs(5)));
        assert!(drafts.take_failure() && !drafts.take_failure());
        let _ = std::fs::remove_dir_all(dir);
    }
}
