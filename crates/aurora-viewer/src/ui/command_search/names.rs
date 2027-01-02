//! The names of the inventory for the command palette. They are copied a
//! part at a time on the frame, then prepared and searched on a thread: an
//! inventory of 100,000 items makes no frame longer.

use super::order::Order;
use super::rank::{Fit, Query, Text};
use crate::world::appearance::system_folder;
use crate::world::inventory::Inventory;
use aurora_net::inventory::InvItem;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// The type of the Trash folder.
pub(super) const TRASH: i32 = 14;
/// The time the names take of a frame.
const FRAME_SHARE: Duration = Duration::from_micros(700);
/// Items copied between two looks at the clock.
const AT_ONCE: usize = 128;
/// The names are read again this long after the last reading at the
/// earliest, in seconds: an inventory still on its way changes all the time.
const PAUSE: f64 = 1.0;

/// Whether an item is found by its own name: not a link, nor what the
/// palette lists another way (landmarks, environments).
pub(super) fn is_listed(item: &InvItem) -> bool {
    !matches!(item.asset_type, 3 | 24 | 25 | 56) && !item.name.trim().is_empty()
}

/// How an item is named in the usage.
pub(super) fn key(id: Uuid) -> String {
    format!("item:{id}")
}

pub(super) fn of_key(key: &str) -> Option<Uuid> {
    key.strip_prefix("item:")?.parse().ok()
}

/// An item as it is copied, before its name is folded.
struct Raw {
    id: Uuid,
    name: String,
    created: i64,
}

struct Name {
    id: Uuid,
    text: Text,
    created: i64,
}

/// What the names were read from.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Mark {
    root: Uuid,
    items: u64,
    folders: u64,
}

impl Mark {
    fn of(inv: &Inventory) -> Self {
        Self {
            root: inv.root,
            items: inv.items.revision(),
            folders: inv.generation,
        }
    }
}

/// The own folders of an inventory, read in parts.
struct Walk {
    mark: Mark,
    /// The folders still to read, and what is read of the last one.
    folders: Vec<Uuid>,
    read: Vec<Uuid>,
    seen: HashSet<Uuid>,
    names: Vec<Raw>,
}

impl Walk {
    fn new(inv: &Inventory) -> Self {
        let mut seen = HashSet::new();
        // what is thrown away is not looked for
        seen.extend(system_folder(inv, TRASH));
        Self {
            mark: Mark::of(inv),
            folders: vec![inv.root],
            read: Vec::new(),
            seen,
            names: Vec::new(),
        }
    }

    /// Reads on until `goes_on` says no; true when all is read.
    fn step(&mut self, inv: &Inventory, goes_on: &dyn Fn() -> bool) -> bool {
        while let Some(id) = self.folders.pop() {
            let Some(folder) = inv.folders.get(&id).filter(|f| !f.library) else {
                self.read.clear();
                continue;
            };
            if self.read.is_empty() && !self.seen.insert(id) {
                continue;
            }
            // (it changed between two frames, as by a new name that sorts an
            // item elsewhere: from its start again)
            if !folder.items.starts_with(&self.read) {
                self.read.clear();
            }
            for part in folder.items[self.read.len()..].chunks(AT_ONCE) {
                let items = part.iter().filter_map(|id| inv.items.get(id));
                self.names.extend(items.filter(|item| is_listed(item)).map(|item| Raw {
                    id: item.id,
                    name: item.name.clone(),
                    created: item.created_at,
                }));
                self.read.extend(part);
                if !goes_on() {
                    self.folders.push(id);
                    return false;
                }
            }
            self.read.clear();
            self.folders.extend(folder.children.iter().rev());
            if !goes_on() {
                return self.folders.is_empty();
            }
        }
        true
    }
}

/// What a search found of the inventory: the best, and how many there are in
/// all.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Found {
    pub best: Vec<Item>,
    pub all: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Item {
    pub id: Uuid,
    pub fit: Option<Fit>,
    pub used: f64,
    pub len: usize,
}

impl Item {
    pub(super) fn order(&self, query: &Query) -> Order {
        let fit = self.fit.unwrap_or(Fit::NONE);
        Order::item(self.len, fit, self.used, query.is_one_word())
    }
}

/// The names that fit `query`, the best first, up to `most`; an empty query
/// finds everything, the newest first.
fn search(names: &[Name], query: &Query, used: &HashMap<Uuid, f64>, most: usize) -> Found {
    let plain = query.is_empty();
    let mut found: Vec<(Item, i64)> = Vec::new();
    for name in names {
        let fit = query.fit(&name.text);
        if fit.is_none() && !plain {
            continue;
        }
        let item = Item {
            id: name.id,
            fit,
            used: used.get(&name.id).copied().unwrap_or_default(),
            len: name.text.len(),
        };
        found.push((item, name.created));
    }
    let all = found.len();
    found.sort_unstable_by(|(a, newer), (b, new)| {
        let best = if plain {
            std::cmp::Ordering::Equal
        } else {
            a.order(query).cmp(&b.order(query))
        };
        best.then(new.cmp(newer)).then(a.id.cmp(&b.id))
    });
    found.truncate(most);
    Found {
        best: found.into_iter().map(|(item, _)| item).collect(),
        all,
    }
}

/// What a search was made for: what is typed, in the names of which reading,
/// and with which usage (`Usage::changes`; `None`: it does not count).
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Asked {
    pub query: String,
    reading: u64,
    usage: Option<u64>,
}

/// The names of the inventory, kept while the palette is closed.
#[derive(Default)]
pub(super) struct Names {
    walk: Option<Walk>,
    making: Option<(Mark, mpsc::Receiver<Arc<[Name]>>)>,
    /// The last reading, and its number.
    names: Option<Arc<[Name]>>,
    reading: u64,
    mark: Option<Mark>,
    /// When the last reading ended.
    read_at: f64,
    searching: Option<(Asked, mpsc::Receiver<Found>)>,
    found: Option<(Asked, Found)>,
    /// A test holds the answers of the thread back.
    #[cfg(test)]
    pub(super) held: bool,
}

fn on_a_thread<T: Send + 'static>(ctx: &egui::Context, work: impl FnOnce() -> T + Send + 'static) -> Option<mpsc::Receiver<T>> {
    let (send, answer) = mpsc::channel();
    let ctx = ctx.clone();
    let work = move || {
        // (nobody waits any more: the palette closed or something else is
        // typed)
        let _ = send.send(work());
        ctx.request_repaint();
    };
    match std::thread::Builder::new().name("aurora-command-search".into()).spawn(work) {
        Ok(_) => Some(answer),
        Err(e) => {
            log::warn!("command search: the inventory is not searched: {e}");
            None
        }
    }
}

impl Names {
    /// Reads on in the inventory when it changed. Once a frame while the
    /// palette is open.
    pub(super) fn follow(&mut self, ctx: &egui::Context, inv: &Inventory, now: f64) {
        let started = Instant::now();
        self.follow_while(ctx, inv, now, &|| started.elapsed() < FRAME_SHARE);
    }

    fn follow_while(&mut self, ctx: &egui::Context, inv: &Inventory, now: f64, goes_on: &dyn Fn() -> bool) {
        if self.mark.is_some_and(|mark| mark.root != inv.root) {
            // another account
            *self = Self::default();
        }
        if let Some((mark, names)) = &self.making {
            match names.try_recv() {
                Ok(names) => {
                    self.mark = Some(*mark);
                    let old = self.names.replace(names);
                    self.reading += 1;
                    if let Some(old) = old {
                        // (freeing 100,000 names takes longer than a frame has)
                        drop(on_a_thread(ctx, move || drop(old)));
                    }
                    self.read_at = now;
                    self.making = None;
                }
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => self.making = None,
            }
        }
        if self.walk.is_none() {
            let rested = self.names.is_none() || now - self.read_at >= PAUSE || now < self.read_at;
            if self.mark == Some(Mark::of(inv)) || !rested {
                return;
            }
            self.walk = Some(Walk::new(inv));
        }
        let Some(mut walk) = self.walk.take() else { return };
        if !walk.step(inv, goes_on) {
            self.walk = Some(walk);
            ctx.request_repaint();
            return;
        }
        let Walk { mark, names, .. } = walk;
        self.making = on_a_thread(ctx, move || {
            let name = |raw: Raw| Name {
                id: raw.id,
                text: Text::new(&raw.name, "", ""),
                created: raw.created,
            };
            // (one read twice, as its folder changed: as it was last)
            let mut seen = HashSet::new();
            names.into_iter().rev().filter(|raw| seen.insert(raw.id)).map(name).collect()
        })
        .map(|names| (mark, names));
    }

    /// Looks for `query`; `true` when what was found is for it. What was
    /// found before stays until then. A newer reading and another usage are
    /// searched too, without a wait.
    pub(super) fn ask(
        &mut self,
        ctx: &egui::Context,
        query: &Query,
        usage: Option<u64>,
        used: &dyn Fn() -> HashMap<Uuid, f64>,
        most: usize,
    ) -> bool {
        self.take();
        let Some(names) = &self.names else { return false };
        let asked = Asked {
            query: query.whole().to_owned(),
            reading: self.reading,
            usage,
        };
        let same = self.found.as_ref().is_some_and(|(found, _)| found.query == asked.query);
        if self.found.as_ref().is_some_and(|(found, _)| *found == asked) {
            return true;
        }
        // one at a time: what is typed meanwhile is looked for next
        if self.searching.is_none() {
            let (names, query, used) = (names.clone(), query.clone(), used());
            match on_a_thread(ctx, move || search(&names, &query, &used, most)) {
                Some(answer) => self.searching = Some((asked, answer)),
                None => return true,
            }
        }
        same
    }

    fn take(&mut self) {
        #[cfg(test)]
        if self.held {
            return;
        }
        if let Some((asked, answer)) = &self.searching {
            match answer.try_recv() {
                Ok(found) => {
                    self.found = Some((asked.clone(), found));
                    self.searching = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => self.searching = None,
            }
        }
    }

    pub(super) fn found(&self) -> Option<&Found> {
        self.found.as_ref().map(|(_, found)| found)
    }

    /// Which search `found` is of.
    pub(super) fn version(&self) -> Option<&Asked> {
        self.found.as_ref().map(|(asked, _)| asked)
    }

    /// The inventory was never read to its end yet.
    pub(super) fn is_unread(&self) -> bool {
        self.names.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::inventory::{FetchState, Folder};

    const ROOT: u128 = 1;

    fn folder(inv: &mut Inventory, id: u128, parent: u128, kind: i32) {
        let info = aurora_net::inventory::InvFolder {
            id: Uuid::from_u128(id),
            parent: Uuid::from_u128(parent),
            name: format!("folder {id}"),
            type_default: kind,
            version: 1,
            ..Default::default()
        };
        let folder = Folder {
            info,
            children: Vec::new(),
            items: Vec::new(),
            state: FetchState::Fetched,
            library: false,
        };
        inv.folders.insert(Uuid::from_u128(id), folder);
        if let Some(parent) = inv.folders.get_mut(&Uuid::from_u128(parent)) {
            parent.children.push(Uuid::from_u128(id));
        }
        inv.generation += 1;
    }

    fn item(inv: &mut Inventory, id: u128, parent: u128, kind: i32, name: &str) {
        let (id, parent) = (Uuid::from_u128(id), Uuid::from_u128(parent));
        let item = InvItem {
            id,
            parent,
            name: name.into(),
            asset_type: kind,
            created_at: id.as_u128() as i64,
            ..Default::default()
        };
        inv.items.insert(id, item);
        inv.folders.get_mut(&parent).unwrap().items.push(id);
        inv.generation += 1;
    }

    fn inventory() -> Inventory {
        let mut inv = Inventory {
            root: Uuid::from_u128(ROOT),
            ..Default::default()
        };
        folder(&mut inv, ROOT, 0, 8);
        folder(&mut inv, 2, ROOT, TRASH);
        folder(&mut inv, 3, ROOT, -1);
        folder(&mut inv, 4, 3, -1);
        item(&mut inv, 100, 3, 5, "Beach dress");
        item(&mut inv, 101, 4, 6, "Beach towel");
        item(&mut inv, 103, 2, 5, "Beach rag thrown away");
        item(&mut inv, 104, 3, 24, "Beach dress");
        item(&mut inv, 105, 3, 3, "Beach landmark");
        item(&mut inv, 106, 3, 56, "Beach sky");
        inv
    }

    /// Until the thread has answered what `ask` asks.
    fn answered(names: &mut Names, inv: &Inventory, query: &str, now: f64) -> Found {
        let ctx = egui::Context::default();
        let query = Query::new(query);
        for _ in 0..2000 {
            names.follow_while(&ctx, inv, now, &|| true);
            let current = names.making.is_none() && names.mark == Some(Mark::of(inv));
            let done = current && names.ask(&ctx, &query, None, &HashMap::new, 100);
            if done && names.version().is_some_and(|asked| asked.reading == names.reading) {
                return names.found().cloned().unwrap();
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("no answer");
    }

    fn ids(items: &[Item]) -> Vec<u128> {
        items.iter().map(|item| item.id.as_u128()).collect()
    }

    #[test]
    fn links_the_trash_and_what_has_a_list_of_its_own_are_left_out() {
        let found = answered(&mut Names::default(), &inventory(), "beach", 0.0);
        assert_eq!(ids(&found.best), [101, 100], "alike and as long: the newest first");
        assert_eq!(found.all, 2);
    }

    #[test]
    fn nothing_typed_lists_the_newest_first() {
        let found = answered(&mut Names::default(), &inventory(), "", 0.0);
        assert_eq!(ids(&found.best), [101, 100]);
    }

    #[test]
    fn the_library_is_left_out() {
        let mut inv = inventory();
        inv.folders.get_mut(&Uuid::from_u128(4)).unwrap().library = true;
        let found = answered(&mut Names::default(), &inv, "beach", 0.0);
        assert_eq!(ids(&found.best), [100]);
    }

    #[test]
    fn a_change_of_the_inventory_is_found_after_a_pause() {
        let mut names = Names::default();
        let mut inv = inventory();
        answered(&mut names, &inv, "beach", 0.0);
        item(&mut inv, 200, 4, 5, "Beach hat");
        let ctx = egui::Context::default();
        names.follow_while(&ctx, &inv, PAUSE / 2.0, &|| true);
        assert!(names.walk.is_none() && names.making.is_none(), "not at once");
        let found = answered(&mut names, &inv, "beach", PAUSE * 2.0);
        assert_eq!(ids(&found.best), [200, 101, 100]);
    }

    /// What was used since comes first, though nothing else changed.
    #[test]
    fn another_usage_is_searched_again() {
        let (mut names, inv) = (Names::default(), inventory());
        let ctx = egui::Context::default();
        assert!(!names.ask(&ctx, &Query::new("beach"), None, &HashMap::new, 100), "not read yet");
        assert_eq!(ids(&answered(&mut names, &inv, "beach", 0.0).best), [101, 100]);
        let used = || HashMap::from([(Uuid::from_u128(100), 1.0)]);
        for _ in 0..2000 {
            assert!(names.ask(&ctx, &Query::new("beach"), Some(1), &used, 100), "no wait for it");
            if names.version().is_some_and(|asked| asked.usage == Some(1)) {
                assert_eq!(ids(&names.found().unwrap().best), [100, 101]);
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("no answer");
    }

    #[test]
    fn a_reading_goes_on_where_a_frame_left_it() {
        let mut inv = inventory();
        for id in 0..(AT_ONCE as u128 * 3) {
            item(&mut inv, 1000 + id, 4, 7, "Note");
        }
        let mut walk = Walk::new(&inv);
        let mut frames = 1;
        while !walk.step(&inv, &|| false) {
            frames += 1;
        }
        assert!(frames >= 4, "{frames}");
        assert_eq!(walk.names.len(), 2 + AT_ONCE * 3, "each once");
    }

    /// A new name sorts an item elsewhere in its folder.
    #[test]
    fn a_folder_that_changes_while_it_is_read_lists_each_item_once() {
        let mut inv = inventory();
        let count = AT_ONCE + 1;
        for id in 0..count as u128 {
            item(&mut inv, 1000 + id, 4, 7, "Note");
        }
        let (mut names, ctx) = (Names::default(), egui::Context::default());
        let in_part = |names: &Names| names.walk.as_ref().is_some_and(|walk| walk.read.len() == AT_ONCE);
        while !in_part(&names) {
            assert!(names.making.is_none(), "read to its end");
            names.follow_while(&ctx, &inv, 0.0, &|| false);
        }
        let moved = Uuid::from_u128(1000);
        inv.items.get_mut(&moved).unwrap().name = "Note, the last one".into();
        let items = &mut inv.folders.get_mut(&Uuid::from_u128(4)).unwrap().items;
        items.retain(|id| *id != moved);
        items.push(moved);
        while names.making.is_none() {
            names.follow_while(&ctx, &inv, 0.0, &|| false);
        }
        let (_, made) = names.making.take().expect("the names");
        let made = made.recv().expect("the names");
        let notes: Vec<&Name> = made.iter().filter(|name| name.id.as_u128() >= 1000).collect();
        let ids: HashSet<Uuid> = notes.iter().map(|name| name.id).collect();
        assert_eq!((notes.len(), ids.len()), (count, count), "none twice, none left out");
        let fits = |typed: &str| notes.iter().filter(|name| Query::new(typed).fit(&name.text).is_some()).count();
        assert_eq!(fits("last one"), 1, "by its new name");
    }

    #[test]
    fn the_list_is_cut_but_everything_is_counted() {
        let names: Vec<Name> = (0..500)
            .map(|n| Name {
                id: Uuid::from_u128(n),
                text: Text::new("Box", "", ""),
                created: n as i64,
            })
            .collect();
        let used = HashMap::from([(Uuid::from_u128(7), 3.0)]);
        let found = search(&names, &Query::new("box"), &used, 100);
        assert_eq!((found.best.len(), found.all), (100, 500));
        assert_eq!(found.best[0].id, Uuid::from_u128(7), "used before");
        assert_eq!(found.best[1].id, Uuid::from_u128(499));
    }

    #[test]
    fn a_key_leads_back_to_its_item() {
        let id = Uuid::from_u128(77);
        assert_eq!(of_key(&key(id)), Some(id));
        assert_eq!(of_key("place:77"), None);
    }
}
