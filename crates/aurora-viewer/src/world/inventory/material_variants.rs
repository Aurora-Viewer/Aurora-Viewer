//! Which materials are variants of which (#1372): each variant's item and
//! the item of its original, noted when the material editor's Variants card
//! makes the variant (`ui/texture_library/material_variants.rs`).
//!
//! An Aurora addition, so it stays on this PC: the account keeps the links
//! in a small file (`material_variants.json`), read and written by a thread
//! of its own, and nothing is written to the items nor read from them
//! (AGENTS.md, "No data of our own in shared places"). Another computer or
//! another viewer sees separate materials. The demo keeps them in memory.
//!
//! A link outlives its items: an inventory still loading looks the same as
//! one whose item was deleted, so none is dropped on that ground.

use crossbeam_channel::{self as mpsc, Receiver, Sender};
use std::collections::HashMap;
use std::path::PathBuf;
use std::thread::JoinHandle;
use uuid::Uuid;

pub const FILE: &str = "material_variants.json";

/// Each variant's item and its original's; the file holds the same.
pub type Links = HashMap<Uuid, Uuid>;

struct Storage {
    loaded: Receiver<Links>,
    writer: Option<Sender<Links>>,
    worker: Option<JoinHandle<()>>,
}

impl Drop for Storage {
    fn drop(&mut self) {
        self.writer.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[derive(Default)]
pub struct MaterialVariants {
    links: Links,
    /// Bumped by every change of the links.
    revision: u64,
    storage: Option<Storage>,
}

impl std::fmt::Debug for MaterialVariants {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MaterialVariants").field("links", &self.links.len()).finish()
    }
}

impl MaterialVariants {
    /// The account's file, read off the frame thread.
    pub fn load(path: PathBuf) -> Self {
        let (loaded_tx, loaded) = mpsc::unbounded();
        let (writer, writes) = mpsc::unbounded::<Links>();
        let worker = std::thread::Builder::new().name("aurora-material-variants".into()).spawn(move || {
            let file = crate::tolerant::read_list(path.clone());
            let links = file.bytes.map_or_else(Links::new, |bytes| {
                serde_json::from_slice::<Links>(&bytes).unwrap_or_else(|error| {
                    log::warn!("Cannot read the material variants: {error}");
                    crate::tolerant::backup_bytes(&path, bytes);
                    Links::new()
                })
            });
            let _ = loaded_tx.send(links);
            crate::save_retry::write_latest("material variants", &writes, |links| {
                let Some(path) = &file.save_to else { return Ok(()) };
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let bytes = serde_json::to_vec(links).map_err(std::io::Error::other)?;
                crate::atomic_file::write(path, &bytes)
            });
        });
        match worker {
            Ok(worker) => Self {
                storage: Some(Storage {
                    loaded,
                    writer: Some(writer),
                    worker: Some(worker),
                }),
                ..Self::default()
            },
            Err(error) => {
                log::warn!("Cannot start the material variants' storage: {error}");
                Self::default()
            }
        }
    }

    /// Takes the file once it is read. A variant made meanwhile was saved
    /// without the file's links: both are saved again together.
    pub fn poll(&mut self) {
        let Some(saved) = self.storage.as_ref().and_then(|s| s.loaded.try_recv().ok()) else {
            return;
        };
        let made_meanwhile = !self.links.is_empty();
        for (variant, original) in saved {
            self.links.entry(variant).or_insert(original);
        }
        self.revision += 1;
        if made_meanwhile {
            self.save();
        }
    }

    pub fn links(&self) -> &Links {
        &self.links
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// `variant` was made from `original`'s family.
    pub fn link(&mut self, variant: Uuid, original: Uuid) {
        if self.links.insert(variant, original) != Some(original) {
            self.revision += 1;
            self.save();
        }
    }

    fn save(&self) {
        if let Some(writer) = self.storage.as_ref().and_then(|s| s.writer.as_ref()) {
            let _ = writer.send(self.links.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn folder() -> PathBuf {
        std::env::temp_dir().join(format!("aurora-material-variants-{}", Uuid::new_v4()))
    }

    fn loaded(path: PathBuf) -> MaterialVariants {
        let mut variants = MaterialVariants::load(path);
        wait(&variants);
        variants.poll();
        variants
    }

    fn wait(variants: &MaterialVariants) {
        while variants.storage.as_ref().is_some_and(|s| s.loaded.is_empty()) {
            std::thread::yield_now();
        }
    }

    #[test]
    fn the_links_survive_a_relog_and_each_account_has_its_own() {
        let dir = folder();
        let (one, two) = (dir.join("one").join(FILE), dir.join("two").join(FILE));
        loaded(one.clone()).link(id(2), id(1));
        loaded(one.clone()).link(id(3), id(1));
        assert_eq!(loaded(one).links(), &Links::from([(id(2), id(1)), (id(3), id(1))]));
        assert!(loaded(two).links().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_variant_made_before_the_file_is_read_loses_no_link() {
        let dir = folder();
        let path = dir.join(FILE);
        loaded(path.clone()).link(id(2), id(1));
        {
            let mut early = MaterialVariants::load(path.clone());
            early.link(id(3), id(1));
            wait(&early);
            early.poll();
            assert_eq!(early.links().len(), 2);
        }
        assert_eq!(loaded(path).links().len(), 2, "the file has both");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_not_understood_is_kept_aside() {
        let dir = folder();
        let path = dir.join(FILE);
        std::fs::create_dir_all(&dir).expect("folder");
        std::fs::write(&path, b"{ not links").expect("file");
        loaded(path.clone()).link(id(2), id(1));
        assert_eq!(std::fs::read(crate::tolerant::backup_path(&path)).expect("a copy"), b"{ not links");
        assert_eq!(loaded(path).links().len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn only_a_new_link_changes_the_revision() {
        let mut variants = MaterialVariants::default();
        variants.link(id(2), id(1));
        let revision = variants.revision();
        variants.link(id(2), id(1));
        assert_eq!(variants.revision(), revision);
        variants.link(id(3), id(1));
        assert_ne!(variants.revision(), revision);
    }
}
