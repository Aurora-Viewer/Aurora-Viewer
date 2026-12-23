// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsgridhandler.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, arminweatherwax
//     Authors: James Cook, Richard Nelson
//     originally LGPL 2.1 only
//   llfilesystem/lldir.cpp, llfilesystem/lldir.h
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Cinder Roxley (FS:CR, per-grid account folders)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! A Legacy Viewer's lists brought into the account, one way and adding
//! only: its files are only read, and what the account has already stays
//! (`HistoryStorage::merge`, `Derender::merge`, `MediaFilter::merge`,
//! `ContactSets::merge_import`). The four files are the same on both sides
//! (LL_PATH_PER_SL_ACCOUNT). Teleport history respects Aurora removals and
//! can also be imported once at the first eligible Agni login.
//!
//! `read` runs away from the frame; `World::merge_legacy_lists` then
//! applies what it found.

use super::contact_sets::CONTACT_SETS_FILE;
use super::contact_sets::importing::{EMPTY_MAP, ImportData};
use super::derender::{self, FileEntries};
use super::tphistory::{self, HistoryItem};
use crate::legacy_profile::{Account, account_folders};
use crate::media::filter::{self, Rule};
use std::io::Read;
use std::path::{Path, PathBuf};

/// Large enough for years of history, bounded before parsing.
const MAX_BYTES: u64 = 16 * 1024 * 1024;

/// The lists to take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parts {
    pub teleports: bool,
    pub derender: bool,
    pub media: bool,
    pub contact_sets: bool,
}

impl Default for Parts {
    fn default() -> Self {
        Parts {
            teleports: true,
            derender: true,
            media: true,
            contact_sets: true,
        }
    }
}

/// How much each file holds, shown before importing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub teleports: usize,
    pub derender: usize,
    pub media: usize,
    pub contact_sets: usize,
}

impl Counts {
    fn any(&self) -> bool {
        *self != Counts::default()
    }
}

/// An account's folder of a Legacy Viewer.
pub struct Found {
    pub dir: PathBuf,
    pub counts: Counts,
    pub lists: Lists,
}

/// A folder as the import window shows it.
pub struct Folder {
    pub dir: PathBuf,
    pub counts: Counts,
    /// Files in it that could not be read.
    pub unreadable: Vec<&'static str>,
}

impl Found {
    /// What the import window shows of it.
    pub fn folder(&self) -> Folder {
        Folder {
            dir: self.dir.clone(),
            counts: self.counts,
            unreadable: self.lists.unreadable.clone(),
        }
    }
}

/// What a Legacy Viewer's account folder holds.
#[derive(Default)]
pub struct Lists {
    history: Vec<HistoryItem>,
    derender: Option<FileEntries>,
    media: Vec<Rule>,
    contact_sets: Option<ImportData>,
    /// Files that exist and could not be read.
    unreadable: Vec<&'static str>,
}

impl Lists {
    fn counts(&self) -> Counts {
        Counts {
            teleports: self.history.len(),
            derender: self.derender.as_ref().map_or(0, FileEntries::len),
            media: self.media.len(),
            contact_sets: self.contact_sets.as_ref().map_or(0, ImportData::count),
        }
    }

    /// Drop the lists not asked for.
    pub fn keep(&mut self, parts: Parts) {
        if !parts.teleports {
            self.history.clear();
        }
        if !parts.derender {
            self.derender = None;
        }
        if !parts.media {
            self.media.clear();
        }
        if !parts.contact_sets {
            self.contact_sets = None;
        }
    }
}

/// What an import changed.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    pub teleports: usize,
    pub derender: usize,
    pub media: usize,
    pub contact_sets: usize,
    pub unreadable: Vec<&'static str>,
    /// Lists that could not be written: they stay as they were.
    pub unsaved: Vec<&'static str>,
    /// Our avatar sat on something that left the world.
    pub unseated: bool,
}

impl Report {
    pub fn total(&self) -> usize {
        self.teleports + self.derender + self.media + self.contact_sets
    }
}

/// The file's bytes, None when it is absent. Unreadable or too large: named
/// in `unreadable`.
fn bytes(folder: &Path, name: &'static str, unreadable: &mut Vec<&'static str>) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    let read = std::fs::File::open(folder.join(name)).and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut data));
    match read {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Ok(_) if data.len() as u64 <= MAX_BYTES => Some(data),
        result => {
            log::warn!("Legacy Viewer list {name} not read: {result:?}");
            unreadable.push(name);
            None
        }
    }
}

/// The account's folders that hold a list, read, a folder shared by two
/// viewers once.
pub fn find(apps: &[PathBuf], account: &Account) -> Vec<Found> {
    find_folders(account_folders(apps, account), read)
}

/// Accept a matching account folder or search a chosen viewer data folder.
pub fn find_chosen(dir: PathBuf, account: &Account) -> Vec<Found> {
    if dir
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| account.owns(name))
    {
        find_folders(vec![dir], read)
    } else {
        find(&[dir], account)
    }
}

/// For login, read only teleport history and combine the detected folders.
pub fn find_history(apps: &[PathBuf], account: &Account) -> Vec<HistoryItem> {
    find_folders(account_folders(apps, account), read_history)
        .into_iter()
        .flat_map(|found| found.lists.history)
        .collect()
}

fn find_folders(folders: Vec<PathBuf>, read: impl Fn(&Path) -> Lists) -> Vec<Found> {
    let mut seen = Vec::new();
    let mut found = Vec::new();
    for dir in folders {
        let real = dir.canonicalize().unwrap_or_else(|_| dir.clone());
        if seen.contains(&real) {
            continue;
        }
        seen.push(real);
        let lists = read(&dir);
        let counts = lists.counts();
        if counts.any() || !lists.unreadable.is_empty() {
            found.push(Found { dir, counts, lists });
        }
    }
    found
}

fn read_history(folder: &Path) -> Lists {
    let mut lists = Lists::default();
    if let Some(data) = bytes(folder, tphistory::TELEPORT_HISTORY_FILE, &mut lists.unreadable) {
        lists.history = tphistory::places(String::from_utf8_lossy(&data).as_bytes());
    }
    lists
}

/// Read the lists of an account folder.
pub fn read(folder: &Path) -> Lists {
    let mut lists = read_history(folder);
    let failed = &mut lists.unreadable;
    if let Some(data) = bytes(folder, derender::FILE, failed) {
        match FileEntries::from_xml(&data) {
            Ok(file) => lists.derender = Some(file),
            Err(e) => {
                log::warn!("Legacy Viewer asset blacklist unreadable: {e}");
                failed.push(derender::FILE);
            }
        }
    }
    if let Some(data) = bytes(folder, filter::FILE, failed) {
        match filter::parse(&data) {
            Ok(rules) => lists.media = rules,
            Err(e) => {
                log::warn!("Legacy Viewer media list unreadable: {e}");
                failed.push(filter::FILE);
            }
        }
    }
    if let Some(data) = bytes(folder, CONTACT_SETS_FILE, failed) {
        match ImportData::from_legacy_xml(&data) {
            Ok((sets, skipped)) => {
                if skipped > 0 {
                    log::info!("Legacy Viewer contact sets: {skipped} entries left out, unreadable");
                }
                lists.contact_sets = Some(sets);
            }
            Err(EMPTY_MAP) => {}
            Err(e) => {
                log::warn!("Legacy Viewer contact sets unreadable: {e}");
                failed.push(CONTACT_SETS_FILE);
            }
        }
    }
    lists
}

impl super::World {
    /// Add what `read` found to the account's lists.
    pub fn merge_legacy_lists(&mut self, lists: Lists) -> Report {
        let mut report = Report {
            unreadable: lists.unreadable,
            ..Report::default()
        };
        match self.tp_storage.merge(lists.history) {
            Ok(changed) => report.teleports = changed,
            Err(e) => {
                log::warn!("teleport history not saved: {e}");
                report.unsaved.push(tphistory::TELEPORT_HISTORY_FILE);
            }
        }
        match self.media_filter.merge(lists.media) {
            Ok(added) => report.media = added,
            Err(e) => {
                log::warn!("media filter list not saved: {e}");
                report.unsaved.push(filter::FILE);
            }
        }
        if let Some(file) = lists.derender {
            match self.merge_derender(file) {
                Ok(merged) => (report.derender, report.unseated) = merged,
                Err(e) => {
                    log::warn!("asset blacklist not saved: {e}");
                    report.unsaved.push(derender::FILE);
                }
            }
        }
        if let Some(data) = lists.contact_sets {
            let adds = data.adds(&self.contact_sets);
            if adds > 0 {
                let social = &self.social;
                match self.contact_sets.merge_import_queued(data, |id| social.is_friend(id)) {
                    Ok(_) => report.contact_sets = adds,
                    Err(e) => {
                        log::warn!("contact sets not saved: {e}");
                        report.unsaved.push(CONTACT_SETS_FILE);
                    }
                }
            }
        }
        report
    }
}

#[cfg(test)]
mod tests {
    use super::super::derender::tests_support::demo_world;
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("aurora-legacy-lists-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        dir
    }

    fn write_lists(dir: &Path) {
        // as the Legacy Viewer writes them
        std::fs::write(
            dir.join(tphistory::TELEPORT_HISTORY_FILE),
            "{'date':d\"2017-06-21T03:13:59.28Z\",'global_pos':[r462388,r303008,r2402.53],'slurl':'','title':'A place, A region'}\n",
        )
        .expect("history");
        std::fs::write(
            dir.join(filter::FILE),
            "<llsd><array><map><key>action</key><string>deny</string><key>domain</key><string>tracker.example</string></map></array></llsd>",
        )
        .expect("media");
        std::fs::write(
            dir.join(derender::FILE),
            "<llsd><map><key>7d4581af-c4ca-6003-e2a4-3038efea2a25</key><map><key>asset_name</key><string>A thing</string>\
             <key>asset_type</key><integer>6</integer><key>asset_date</key><string>2024-01-02 03:04:05</string></map></map></llsd>",
        )
        .expect("derender");
        std::fs::write(
            dir.join(CONTACT_SETS_FILE),
            "<llsd><map><key>Friends</key><map><key>color</key><array><real>0.5</real><real>0.5</real><real>0.5</real></array>\
             <key>friends</key><map><key>00000000-0000-0000-0000-000000000042</key><string></string></map></map></map></llsd>",
        )
        .expect("contact sets");
    }

    #[test]
    fn find_takes_the_account_s_folder_once_and_the_ticked_lists() {
        let root = folder("find");
        let dir = root.join("mira_resident");
        std::fs::create_dir_all(&dir).expect("account");
        std::fs::create_dir_all(root.join("someone_else")).expect("other");
        write_lists(&dir);
        write_lists(&root.join("someone_else"));
        let account = Account {
            first: "Mira".into(),
            last: "Resident".into(),
            grid: "agni".into(),
            labels: Vec::new(),
        };
        let mut found = find(&[root.clone(), root.clone()], &account);
        assert_eq!(found.len(), 1);
        assert_eq!(find_chosen(root.clone(), &account)[0].dir, dir);
        assert_eq!(find_chosen(dir.clone(), &account)[0].dir, dir);
        assert!(find_chosen(root.join("someone_else"), &account).is_empty());
        let Found {
            dir: at,
            counts,
            mut lists,
        } = found.remove(0);
        assert_eq!(at, dir);
        assert_eq!(
            counts,
            Counts {
                teleports: 1,
                derender: 1,
                media: 1,
                // the set and its member, as the result counts them
                contact_sets: 2
            }
        );
        lists.keep(Parts {
            media: false,
            contact_sets: false,
            derender: false,
            ..Parts::default()
        });
        let (mut world, _) = demo_world();
        let report = world.merge_legacy_lists(lists);
        assert_eq!((report.teleports, report.total()), (1, 1));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// On the beta grid, the account's folders named with the beta grid's
    /// labels (LLDir::setLindenUserDir with LLGridManager::getGridLabel, the
    /// same suffix as its chat log folder), never its main-grid folder nor
    /// another grid's.
    #[test]
    fn find_on_the_beta_grid_reads_its_beta_folders_only() {
        let root = folder("find-beta");
        for name in [
            "mira_resident",
            "mira_resident.second_life_beta",
            "mira_resident.aditi",
            "mira_resident.osgrid",
            "mira_resident.my_beta_grid",
        ] {
            std::fs::create_dir_all(root.join(name)).expect("account");
            write_lists(&root.join(name));
        }
        let account = Account {
            first: "Mira".into(),
            last: "Resident".into(),
            grid: "aditi".into(),
            labels: Vec::new(),
        };
        let found: Vec<PathBuf> = find(std::slice::from_ref(&root), &account).into_iter().map(|f| f.dir).collect();
        assert_eq!(
            found,
            [root.join("mira_resident.aditi"), root.join("mira_resident.second_life_beta")]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_contact_file_with_nicknames_alone_counts() {
        let dir = folder("nicknames");
        std::fs::write(
            dir.join(CONTACT_SETS_FILE),
            "<llsd><map><key>Pseudonyms</key><map><key>00000000-0000-0000-0000-000000000042</key><string>Nick</string></map></map></llsd>",
        )
        .expect("contact sets");
        assert_eq!(read(&dir).counts().contact_sets, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_lists_import_keeps_removed_and_cleared_teleports_out() {
        let dir = folder("teleport-removals");
        write_lists(&dir);
        let (mut world, _) = demo_world();
        world.tp_storage = tphistory::HistoryStorage::in_memory(Vec::new());
        assert_eq!(world.merge_legacy_lists(read(&dir)).teleports, 1);
        world.tp_storage.remove(0);
        let report = world.merge_legacy_lists(read(&dir));
        assert_eq!(report.teleports, 0);
        assert!(report.unsaved.is_empty());
        world.tp_storage.clear();
        assert_eq!(world.merge_legacy_lists(read(&dir)).teleports, 0);
        assert!(world.tp_storage.items.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_list_comes_in_once() {
        let dir = folder("once");
        write_lists(&dir);
        let (mut world, _) = demo_world();
        let report = world.merge_legacy_lists(read(&dir));
        assert_eq!(
            (report.teleports, report.derender, report.media, report.contact_sets),
            (1, 1, 1, 2),
            "the set and its member"
        );
        assert!(report.unreadable.is_empty());
        assert_eq!(world.merge_legacy_lists(read(&dir)), Report::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_window_counts_contact_sets_as_their_first_import_does() {
        let dir = folder("set-count");
        let id = |n: u128| uuid::Uuid::from_u128(n);
        let colour = "<key>color</key><array><real>0.5</real><real>0.5</real><real>0.5</real></array>";
        std::fs::write(
            dir.join(CONTACT_SETS_FILE),
            format!(
                "<llsd><map>\
                 <key>Work</key><map>{colour}<key>friends</key><map><key>{}</key><string></string><key>{}</key><string></string></map></map>\
                 <key>Empty</key><map>{colour}<key>friends</key><map></map></map>\
                 <key>extraAvs</key><map><key>{}</key><string></string></map>\
                 <key>Pseudonyms</key><map><key>{}</key><string>Nick</string></map>\
                 </map></llsd>",
                id(0x41),
                id(0x42),
                id(0x43),
                id(0x44)
            ),
        )
        .expect("contact sets");
        let lists = read(&dir);
        let shown = lists.counts().contact_sets;
        // two sets, two members, one resident outside the friends, one nickname
        assert_eq!(shown, 6);
        let (mut world, _) = demo_world();
        world.contact_sets = Default::default();
        assert_eq!(world.merge_legacy_lists(lists).contact_sets, shown);
        assert_eq!(world.merge_legacy_lists(read(&dir)).contact_sets, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn contact_sets_that_cannot_be_saved_are_not_counted() {
        let dir = folder("unsaved");
        write_lists(&dir);
        let (mut world, _) = demo_world();
        // a file where the account's folder should be
        let blocker = dir.join("blocker");
        std::fs::write(&blocker, "").expect("blocker");
        world.contact_sets = crate::world::contact_sets::ContactSets::load(blocker.join(CONTACT_SETS_FILE));
        let report = world.merge_legacy_lists(read(&dir));
        assert_eq!(report.unsaved, [CONTACT_SETS_FILE]);
        assert_eq!(report.contact_sets, 0);
        assert_eq!(
            (report.teleports, report.derender, report.media),
            (1, 1, 1),
            "the other lists still come in"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_asset_blacklist_that_cannot_be_saved_stays_as_it_was() {
        let dir = folder("derender-unsaved");
        write_lists(&dir);
        let (mut world, _) = demo_world();
        // a file where the account's folder should be
        let blocker = dir.join("blocker");
        std::fs::write(&blocker, "").expect("blocker");
        world.derender = derender::Derender::load(blocker.join(derender::FILE));
        let report = world.merge_legacy_lists(read(&dir));
        assert_eq!(report.unsaved, [derender::FILE]);
        assert_eq!(report.derender, 0);
        let thing: uuid::Uuid = "7d4581af-c4ca-6003-e2a4-3038efea2a25".parse().expect("uuid");
        assert!(!world.derender.contains(&thing), "nothing kept in memory either");
        assert_eq!((report.teleports, report.media), (1, 1), "the other lists still come in");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_without_lists_adds_nothing_and_a_broken_file_is_named() {
        let dir = folder("broken");
        let (mut world, _) = demo_world();
        assert_eq!(world.merge_legacy_lists(read(&dir)), Report::default());

        std::fs::write(dir.join(filter::FILE), "not xml").expect("media");
        std::fs::write(dir.join(CONTACT_SETS_FILE), "<llsd><map></map></llsd>").expect("sets");
        let report = world.merge_legacy_lists(read(&dir));
        assert_eq!(report.unreadable, [filter::FILE], "an empty contact sets file is not an error");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
