//! The residents who answered "Yes, always" to a posing request, kept on this
//! computer only, one file per account and grid. Nothing about them is
//! written on the grid or sent to anyone (AGENTS.md, "No data of our own in
//! shared places"). Their Stop, or a removal from the poser's list, takes
//! them out of the file for good. Those we answered so ourselves have a list
//! of the same kind (`super::given`).
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, time::Duration};
use uuid::Uuid;

/// The account's file on one grid (`grid` from `chat_log::grid_name`).
pub fn file_name(grid: &str) -> String {
    format!("posing_permissions-{grid}.json")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    pub id: Uuid,
    /// Their name when they accepted, for the list while they are away.
    #[serde(default)]
    pub name: String,
    /// When they accepted, in seconds since 1970.
    #[serde(default)]
    pub since: i64,
}

#[derive(Debug, Default)]
pub struct Permissions {
    people: Vec<Person>,
    path: Option<PathBuf>,
}

impl Permissions {
    /// A file that cannot be read starts empty: those people are asked again.
    pub fn load(path: PathBuf) -> Self {
        Self::load_within(path, crate::saves::BEFORE_READ)
    }

    /// `load`, its save under way waited for `wait` at most. One still not
    /// written then may be a removal: the file would give back a permission
    /// its owner took away, so it is not read.
    pub(super) fn load_within(path: PathBuf, wait: Duration) -> Self {
        if !crate::saves::wait_for(&path, wait) {
            log::warn!("posing permissions not read, their last save is not written: {}", path.display());
            return Self {
                people: Vec::new(),
                path: Some(path),
            };
        }
        let mut people = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice::<Vec<Person>>(&bytes).unwrap_or_else(|e| {
                log::warn!("posing permissions unreadable ({e}): {}", path.display());
                Vec::new()
            }),
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    log::warn!("posing permissions not read ({e}): {}", path.display());
                }
                Vec::new()
            }
        };
        people.retain(|p| !p.id.is_nil());
        let file = path.file_name().unwrap_or_default().display();
        log::info!("posing permissions: {} saved ({file})", people.len());
        Self { people, path: Some(path) }
    }

    /// In memory only (the demo).
    pub fn in_memory(people: Vec<Person>) -> Self {
        Self { people, path: None }
    }

    pub fn contains(&self, id: Uuid) -> bool {
        self.people.iter().any(|p| p.id == id)
    }

    pub fn people(&self) -> &[Person] {
        &self.people
    }

    pub fn add(&mut self, person: Person) {
        self.people.retain(|p| p.id != person.id);
        self.people.push(person);
        self.save();
    }

    /// True when they had a saved permission.
    pub fn remove(&mut self, id: Uuid) -> bool {
        let before = self.people.len();
        self.people.retain(|p| p.id != id);
        let removed = self.people.len() != before;
        if removed {
            self.save();
        }
        removed
    }

    /// Off the frame thread, the newest list last (`saves`).
    fn save(&self) {
        let Some(path) = self.path.clone() else { return };
        let bytes = match serde_json::to_vec_pretty(&self.people) {
            Ok(bytes) => bytes,
            Err(e) => {
                log::warn!("posing permissions not encoded: {e}");
                return;
            }
        };
        crate::saves::replace(path.clone(), move || {
            let written = path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| crate::atomic_file::write(&path, &bytes));
            if let Err(e) = written {
                log::warn!("posing permissions not saved ({e}): {}", path.display());
            }
        });
    }
}
