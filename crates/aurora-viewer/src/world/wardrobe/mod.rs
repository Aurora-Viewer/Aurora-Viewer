//! The Wardrobe: a local index of the clothing, bodies and accessories of
//! an account, with what the inventory does not hold (the store, what an
//! item was created for, its category, its HUDs, its pack and event). The
//! data comes from Wardrobe cards (plain notecards) and from the user, and
//! never leaves the PC. Design and rules: docs/WARDROBE.md. Aurora's own
//! feature; the Legacy Viewer has no equivalent.

/// Wardrobe cards and the creator tool are switched off for the coming
/// releases (the product decision of 2026-11-22): the viewer reads no card
/// notecard, raises no card toast, and shows neither the creator tool nor
/// the card rows of the menus. The parser, the writer, the matching and
/// their tests stay, ready to be switched back on.
pub const CARDS: bool = false;

pub mod card;
pub mod categories;
pub mod demo;
pub mod fit;
pub mod huds;
pub mod look;
pub mod matching;
pub mod scan;
pub mod sort;
pub mod store;

use categories::{Part, Tag};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use store::{Account, Binding, CardState, Catalogue, Edits, KnownKit, Pack, Product, Storage, Store};
use uuid::Uuid;

/// Changes that can be undone, the newest last.
const UNDO_DEPTH: usize = 16;

/// Unix seconds.
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// What one change replaced, to put it back.
#[derive(Default)]
struct Undo {
    stores: Vec<(Uuid, Option<Store>)>,
    packs: Vec<(String, Option<Pack>)>,
    products: Vec<(String, Option<Product>)>,
    bindings: Vec<(Uuid, Option<Binding>)>,
    cards: Vec<(Uuid, Option<CardState>)>,
    /// Creator → store links a store removal took away.
    links: Vec<(Uuid, Option<Uuid>)>,
    kits_known: Option<Vec<KnownKit>>,
}

impl Undo {
    fn is_empty(&self) -> bool {
        self.stores.is_empty()
            && self.packs.is_empty()
            && self.products.is_empty()
            && self.bindings.is_empty()
            && self.cards.is_empty()
            && self.links.is_empty()
            && self.kits_known.is_none()
    }
}

#[derive(Default)]
pub struct Wardrobe {
    pub catalogue: Catalogue,
    pub account: Account,
    edits: Edits,
    storage: Option<Storage>,
    /// Both files are read (always true in the demo and the tests).
    catalogue_read: bool,
    account_read: bool,
    /// Bumped by every change: the cached views rebuild.
    pub revision: u64,
    /// Bumped by the changes of the catalogue only (`index_key`).
    catalogue_revision: u64,
    /// Since the login only: an undo never outlives the session. Each with
    /// its serial, so that a note's Undo undoes its own change only.
    undo: Vec<(u64, Undo)>,
    undo_serial: u64,
    /// A change came before the account file was read: saved once it is.
    account_owed: bool,
}

/// One change of the Wardrobe: what it touches is remembered so that the
/// whole change can be undone.
pub struct Txn<'a> {
    catalogue: &'a mut Catalogue,
    account: &'a mut Account,
    edits: &'a mut Edits,
    undo: Undo,
    /// The keys `undo` already holds: a change of thousands of items
    /// (Auto-sort) checks them in constant time.
    seen: HashSet<(u8, Uuid)>,
    catalogue_changed: bool,
    account_changed: bool,
}

const SEEN_STORE: u8 = 0;
const SEEN_BINDING: u8 = 1;
const SEEN_CARD: u8 = 2;

impl Txn<'_> {
    pub fn catalogue(&self) -> &Catalogue {
        self.catalogue
    }

    pub fn account(&self) -> &Account {
        self.account
    }

    pub fn set_store(&mut self, store: Store) {
        // a store is someone's: never the unknown creator's
        if store.key.is_nil() {
            return;
        }
        let before = self.catalogue.stores.insert(store.key, store.clone());
        self.edits.removed.stores.remove(&store.key);
        self.edits.changed.stores.insert(store.key);
        if self.seen.insert((SEEN_STORE, store.key)) {
            self.undo.stores.push((store.key, before));
        }
        self.catalogue_changed = true;
    }

    pub fn remove_store(&mut self, key: Uuid) {
        if let Some(before) = self.catalogue.stores.remove(&key) {
            self.edits.removed.stores.insert(key);
            // nothing stays linked to a store that is gone
            let linked: Vec<Uuid> = self
                .catalogue
                .creator_stores
                .iter()
                .filter(|(_, store)| **store == key)
                .map(|(c, _)| *c)
                .collect();
            for creator in linked {
                self.catalogue.creator_stores.remove(&creator);
                self.edits.removed.links.insert(creator);
                self.undo.links.push((creator, Some(key)));
            }
            let items: Vec<Uuid> = self
                .account
                .bindings
                .iter()
                .filter(|(_, b)| b.store == Some(key))
                .map(|(id, _)| *id)
                .collect();
            for item in items {
                self.binding(item).store = None;
            }
            if self.seen.insert((SEEN_STORE, key)) {
                self.undo.stores.push((key, Some(before)));
            }
            self.catalogue_changed = true;
        }
    }

    /// Links every item of `creator` to a store of the catalogue, or takes
    /// the link away. Not undone: a link is the user's own, direct choice.
    pub fn link_creator(&mut self, creator: Uuid, store: Option<Uuid>) {
        if creator.is_nil() {
            return;
        }
        match store.filter(|key| !key.is_nil()) {
            Some(key) => {
                self.catalogue.creator_stores.insert(creator, key);
                self.edits.removed.links.remove(&creator);
                self.edits.changed.links.insert(creator);
            }
            None => {
                self.catalogue.creator_stores.remove(&creator);
                self.edits.removed.links.insert(creator);
            }
        }
        self.catalogue_changed = true;
    }

    pub fn set_pack(&mut self, pack: Pack) {
        let before = self.catalogue.packs.insert(pack.key.clone(), pack.clone());
        self.edits.removed.packs.remove(&pack.key);
        self.edits.changed.packs.insert(pack.key.clone());
        if !self.undo.packs.iter().any(|(k, _)| *k == pack.key) {
            self.undo.packs.push((pack.key, before));
        }
        self.catalogue_changed = true;
    }

    pub fn set_product(&mut self, product: Product) {
        let before = self.catalogue.products.insert(product.key.clone(), product.clone());
        self.edits.removed.products.remove(&product.key);
        self.edits.changed.products.insert(product.key.clone());
        if !self.undo.products.iter().any(|(k, _)| *k == product.key) {
            self.undo.products.push((product.key, before));
        }
        self.catalogue_changed = true;
    }

    /// Adds a kit to the alias table, or completes the one of that name and
    /// part with new patterns and sizes.
    pub fn learn_kit(&mut self, kit: KnownKit) {
        if self.undo.kits_known.is_none() {
            self.undo.kits_known = Some(self.catalogue.kits_known.clone());
        }
        match self
            .catalogue
            .kits_known
            .iter_mut()
            .find(|k| k.name.eq_ignore_ascii_case(&kit.name) && k.part == kit.part && k.creator == kit.creator)
        {
            Some(known) => {
                for pattern in kit.patterns {
                    if !known.patterns.contains(&pattern) {
                        known.patterns.push(pattern);
                    }
                }
                for size in kit.sizes {
                    if !known.sizes.iter().any(|s| s.eq_ignore_ascii_case(&size)) {
                        known.sizes.push(size);
                    }
                }
            }
            None => self.catalogue.kits_known.push(kit),
        }
        self.catalogue_changed = true;
    }

    /// The binding of an item, created when the item was not in the
    /// Wardrobe.
    pub fn binding(&mut self, item: Uuid) -> &mut Binding {
        if self.seen.insert((SEEN_BINDING, item)) {
            self.undo.bindings.push((item, self.account.bindings.get(&item).cloned()));
        }
        self.account_changed = true;
        self.account.bindings.entry(item).or_default()
    }

    /// Removes an item from the Wardrobe: its binding and the user's values,
    /// never the item.
    pub fn remove_binding(&mut self, item: Uuid) {
        if let Some(before) = self.account.bindings.remove(&item) {
            if self.seen.insert((SEEN_BINDING, item)) {
                self.undo.bindings.push((item, Some(before)));
            }
            self.account_changed = true;
        }
    }

    pub fn set_card(&mut self, card: Uuid, state: CardState) {
        let before = self.account.cards.insert(card, state);
        if self.seen.insert((SEEN_CARD, card)) {
            self.undo.cards.push((card, before));
        }
        self.account_changed = true;
    }

    /// The rest of the account file (HUD links, kits, view): changed in
    /// place, not undone.
    pub fn account_mut(&mut self) -> &mut Account {
        self.account_changed = true;
        self.account
    }
}

/// An item of the Wardrobe with what the catalogue says of it. Every value
/// follows the precedence of section 6: the user's own, then the product
/// record (the creator's card, else a card the user applied), then what
/// Auto-sort found.
#[derive(Clone, Copy)]
pub struct Entry<'a> {
    pub binding: &'a Binding,
    pub product: Option<&'a Product>,
    pub pack: Option<&'a Pack>,
    pub store: Option<&'a Store>,
}

impl<'a> Entry<'a> {
    pub fn categories(&self) -> &'a [Tag] {
        if let Some(own) = &self.binding.categories {
            return own;
        }
        match self.product {
            Some(product) if !product.categories.is_empty() => &product.categories,
            _ => &self.binding.sorted,
        }
    }

    /// The main category: the first.
    pub fn main(&self) -> Option<&'a Tag> {
        self.categories().first()
    }

    /// The kits the item was created for; empty: everyone.
    pub fn fits(&self) -> &'a [String] {
        match (&self.binding.fits, self.product.and_then(|p| p.fits.as_ref())) {
            (Some(own), _) => own,
            (None, Some(card)) => card,
            (None, None) => &[],
        }
    }

    /// The kit names the item provides to others.
    pub fn kit(&self) -> &'a [String] {
        match (&self.binding.kit, self.product) {
            (Some(own), _) => own,
            (None, Some(product)) => &product.kit,
            (None, None) => &[],
        }
    }

    pub fn part(&self) -> Part {
        if let Some(part) = self.binding.part {
            return part;
        }
        match self.product.and_then(|p| p.part) {
            Some(part) if self.binding.categories.is_none() => part,
            _ => Part::of(self.main()),
        }
    }

    pub fn note(&self) -> Option<&'a str> {
        self.binding
            .note
            .as_deref()
            .or_else(|| self.product.and_then(|p| p.note.as_deref()))
    }

    pub fn event(&self) -> Option<&'a str> {
        self.product
            .and_then(|p| p.event.as_deref())
            .or_else(|| self.pack.and_then(|p| p.event.as_deref()))
    }

    pub fn version(&self) -> Option<&'a str> {
        self.product
            .and_then(|p| p.version.as_deref())
            .or_else(|| self.pack.and_then(|p| p.version.as_deref()))
    }

    /// Whether the item is a demo: the user's word, else its card's, else
    /// `named`, what its name tells.
    pub fn demo(&self, named: bool) -> bool {
        self.demo_said().unwrap_or(named)
    }

    fn demo_said(&self) -> Option<bool> {
        if self.binding.demo.is_some() {
            return self.binding.demo;
        }
        let card = self.card_demo();
        card.then_some(true)
    }

    fn card_demo(&self) -> bool {
        self.product
            .and_then(|p| p.demo)
            .or_else(|| self.pack.map(|p| p.demo))
            .unwrap_or(false)
    }
}

impl Wardrobe {
    /// The files of a logged-in account; the demo and the tests keep
    /// everything in memory (`Default`).
    /// `after` closes with the previous account's last saves: read then.
    pub fn load(catalogue: PathBuf, account: PathBuf, after: Option<crossbeam_channel::Receiver<()>>) -> Self {
        let storage = Storage::open(catalogue, account, after);
        let unread = storage.is_some();
        Wardrobe {
            storage,
            catalogue_read: !unread,
            account_read: !unread,
            ..Wardrobe::default()
        }
    }

    /// In memory, as the demo: nothing is read or written.
    pub fn in_memory() -> Self {
        Wardrobe {
            catalogue_read: true,
            account_read: true,
            ..Wardrobe::default()
        }
    }

    /// Takes the files once they are read. What changed before the read is
    /// kept, but for an item the account's file already has: its stored
    /// values win over what was made without knowing them.
    pub fn poll(&mut self) {
        let Some(storage) = &self.storage else { return };
        if !self.catalogue_read
            && let Some(read) = storage.take_catalogue()
        {
            self.catalogue.merge(read, &self.edits);
            self.catalogue_read = true;
            self.revision += 1;
            self.catalogue_revision += 1;
        }
        if !self.account_read
            && let Some(read) = storage.take_account()
        {
            let early = std::mem::replace(&mut self.account, read);
            for (item, binding) in early.bindings {
                self.account.bindings.entry(item).or_insert(binding);
            }
            self.account.cards.extend(early.cards);
            self.account.hud_links.extend(early.hud_links);
            self.account.hud_excluded.extend(early.hud_excluded);
            self.account.worn_huds.extend(early.worn_huds);
            self.account.my_kits.extend(early.my_kits);
            self.account_read = true;
            self.revision += 1;
            if std::mem::take(&mut self.account_owed) {
                storage.save_account(&self.account);
            }
        }
    }

    /// Both files are read: before that, the Wardrobe shows as loading
    /// rather than empty.
    pub fn ready(&self) -> bool {
        self.catalogue_read && self.account_read
    }

    /// Runs one change and saves what it touched. `undoable`: the change
    /// joins the undo stack (a card, Auto-sort, a removal), where a small
    /// edit (a favourite, a seen tag) does not.
    pub fn change<R>(&mut self, undoable: bool, f: impl FnOnce(&mut Txn) -> R) -> R {
        // a thin shell: the rest is compiled once, not once per caller
        let mut txn = self.begin();
        let result = f(&mut txn);
        let done = (txn.undo, txn.catalogue_changed, txn.account_changed);
        self.finish(undoable, done);
        result
    }

    fn begin(&mut self) -> Txn<'_> {
        Txn {
            catalogue: &mut self.catalogue,
            account: &mut self.account,
            edits: &mut self.edits,
            undo: Undo::default(),
            seen: HashSet::new(),
            catalogue_changed: false,
            account_changed: false,
        }
    }

    fn finish(&mut self, undoable: bool, (undo, catalogue_changed, account_changed): (Undo, bool, bool)) {
        if undoable && !undo.is_empty() {
            self.undo_serial += 1;
            self.undo.push((self.undo_serial, undo));
            if self.undo.len() > UNDO_DEPTH {
                self.undo.remove(0);
            }
        }
        self.saved(catalogue_changed, account_changed);
    }

    fn saved(&mut self, catalogue: bool, account: bool) {
        if !catalogue && !account {
            return;
        }
        self.revision += 1;
        if catalogue {
            self.catalogue_revision += 1;
        }
        if let Some(storage) = &self.storage {
            if catalogue {
                storage.save_catalogue(&self.catalogue, &self.edits);
            }
            // the account file is written whole: not before it is read,
            // or the early change would replace everything in it
            if account && self.account_read {
                storage.save_account(&self.account);
            } else if account {
                self.account_owed = true;
            }
        }
    }

    /// The serial of the newest undoable change.
    pub fn undo_top(&self) -> Option<u64> {
        self.undo.last().map(|(serial, _)| *serial)
    }

    /// Undoes the change `serial` when it is still the newest: a change
    /// made since is never undone in its place.
    pub fn undo_change(&mut self, serial: u64) -> bool {
        self.undo_top() == Some(serial) && self.undo()
    }

    /// Whether a picture file is still named by an item, or by a change
    /// that can still be undone: such a file is not deleted.
    pub fn picture_in_use(&self, name: &str) -> bool {
        let names = |b: &Binding| b.picture_file.as_deref() == Some(name) || b.auto_picture.as_deref() == Some(name);
        self.account.bindings.values().any(names)
            || self
                .undo
                .iter()
                .flat_map(|(_, undo)| undo.bindings.iter())
                .any(|(_, before)| before.as_ref().is_some_and(names))
    }

    /// Puts back what the last undoable change replaced. What the user
    /// changed since on other records stays.
    pub fn undo(&mut self) -> bool {
        let Some((_, undo)) = self.undo.pop() else { return false };
        let catalogue = !undo.stores.is_empty()
            || !undo.packs.is_empty()
            || !undo.products.is_empty()
            || !undo.links.is_empty()
            || undo.kits_known.is_some();
        let account = !undo.bindings.is_empty() || !undo.cards.is_empty();
        for (key, before) in undo.stores {
            match before {
                Some(store) => {
                    self.edits.removed.stores.remove(&key);
                    self.edits.changed.stores.insert(key);
                    self.catalogue.stores.insert(key, store);
                }
                None => {
                    self.catalogue.stores.remove(&key);
                    self.edits.removed.stores.insert(key);
                }
            }
        }
        for (key, before) in undo.packs {
            match before {
                Some(pack) => {
                    self.edits.removed.packs.remove(&key);
                    self.edits.changed.packs.insert(key.clone());
                    self.catalogue.packs.insert(key, pack);
                }
                None => {
                    self.catalogue.packs.remove(&key);
                    self.edits.removed.packs.insert(key);
                }
            }
        }
        for (key, before) in undo.products {
            match before {
                Some(product) => {
                    self.edits.removed.products.remove(&key);
                    self.edits.changed.products.insert(key.clone());
                    self.catalogue.products.insert(key, product);
                }
                None => {
                    self.catalogue.products.remove(&key);
                    self.edits.removed.products.insert(key);
                }
            }
        }
        if let Some(kits) = undo.kits_known {
            self.catalogue.kits_known = kits;
        }
        for (creator, before) in undo.links {
            match before {
                Some(store) => {
                    self.edits.removed.links.remove(&creator);
                    self.edits.changed.links.insert(creator);
                    self.catalogue.creator_stores.insert(creator, store);
                }
                None => {
                    self.catalogue.creator_stores.remove(&creator);
                    self.edits.removed.links.insert(creator);
                }
            }
        }
        for (key, before) in undo.bindings {
            match before {
                Some(binding) => self.account.bindings.insert(key, binding),
                None => self.account.bindings.remove(&key),
            };
        }
        for (key, before) in undo.cards {
            match before {
                Some(state) => self.account.cards.insert(key, state),
                None => self.account.cards.remove(&key),
            };
        }
        self.saved(catalogue, account);
        true
    }

    /// What the inventory index (`scan::Index`) reads of the Wardrobe: the
    /// items, their products, kits, parts and fits, the HUD links and the
    /// catalogue. A favourite, a card seen, a note or the sort order leave
    /// it as it is, and the index is not rebuilt for them. Costs one pass
    /// over the Wardrobe's items, run when `revision` changed.
    pub fn index_key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let one = |value: &dyn Fn(&mut std::collections::hash_map::DefaultHasher)| {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            value(&mut hasher);
            hasher.finish()
        };
        // summed: the maps' order does not count
        let mut sum = 0u64;
        for (item, b) in &self.account.bindings {
            // (the part of a kit follows its category while none is said)
            let part = self.entry(*item).filter(|entry| !entry.kit().is_empty()).map(|entry| entry.part());
            sum = sum.wrapping_add(one(&|h| (item, &b.product, &b.fits, &b.kit, &b.part, part).hash(h)));
        }
        for (tag, links) in [(1u8, &self.account.hud_links), (2u8, &self.account.hud_excluded)] {
            for (item, huds) in links {
                sum = sum.wrapping_add(one(&|h| (tag, item, huds).hash(h)));
            }
        }
        one(&|h| {
            sum.hash(h);
            self.catalogue_revision.hash(h);
            self.account.worn_huds.hash(h);
            for kit in &self.account.my_kits {
                (&kit.name, kit.part, kit.creator, &kit.patterns, &kit.sizes).hash(h);
            }
        })
    }

    pub fn contains(&self, item: &Uuid) -> bool {
        self.account.bindings.contains_key(item)
    }

    /// An item of the Wardrobe with its product, pack and store.
    pub fn entry(&self, item: Uuid) -> Option<Entry<'_>> {
        let binding = self.account.bindings.get(&item)?;
        let product = binding.product.as_ref().and_then(|key| self.catalogue.products.get(key));
        let pack = product.and_then(|p| self.catalogue.packs.get(&p.pack));
        let store = pack.and_then(|p| self.catalogue.stores.get(&p.store));
        Some(Entry {
            binding,
            product,
            pack,
            store,
        })
    }

    /// The store of an item, by precedence: the one the user gave this
    /// item, its pack's (a card), the one the user linked to its creator,
    /// the one a card of another pack named for that creator.
    pub fn store_of<'a>(&'a self, entry: Option<&Entry<'a>>, creator: Uuid) -> Option<&'a Store> {
        let stores = &self.catalogue.stores;
        // an item whose creator is not known yet has no creator's store:
        // no record may stand for "nobody"
        let known = (!creator.is_nil()).then_some(creator);
        entry
            .and_then(|e| e.binding.store)
            .and_then(|key| stores.get(&key))
            .or_else(|| entry.and_then(|e| e.store))
            .or_else(|| {
                known
                    .and_then(|c| self.catalogue.creator_stores.get(&c))
                    .and_then(|key| stores.get(key))
            })
            .or_else(|| known.and_then(|c| stores.get(&c)))
    }

    /// The copies of each product in this account: product key → items.
    #[cfg(test)]
    pub fn copies(&self) -> HashMap<&str, Vec<Uuid>> {
        let mut copies: HashMap<&str, Vec<Uuid>> = HashMap::new();
        for (item, binding) in &self.account.bindings {
            if let Some(key) = &binding.product {
                copies.entry(key.as_str()).or_default().push(*item);
            }
        }
        copies
    }
}

/// The Wardrobe of the logged-in account and its index, shared by every
/// window that shows it, like the saved smart searches
/// (`ui/inventory/smart_store.rs`).
#[derive(Default)]
pub struct Shared {
    pub wardrobe: Wardrobe,
    pub index: scan::Index,
    /// The Wardrobe cards read this session, by notecard item.
    pub cards: HashMap<Uuid, Loaded>,
    /// Where the account keeps the pictures the user chose; `None` in the
    /// demo, which keeps them in memory.
    pub pictures: Option<PathBuf>,
    /// Where the stores' logos given by the user are kept, shared by the
    /// accounts of the PC like the catalogue.
    pub logos: Option<PathBuf>,
    /// The inventory window has no Wardrobe mode now (the Legacy style, the
    /// dual panels): "Show in Wardrobe" is not offered.
    pub no_mode: bool,
}

/// The folder of the stores' logos, in the catalogue's folder.
pub const LOGOS_FOLDER: &str = "logos";

/// The account's folder of chosen pictures.
pub const PICTURES_FOLDER: &str = "wardrobe-pictures";

/// A Wardrobe card read from its notecard.
#[derive(Clone, Debug)]
pub struct Loaded {
    pub card: card::Card,
    /// The notecard's creator: who wrote the card.
    pub creator: Uuid,
    /// The items the notecard embeds (name, asset id).
    pub embedded: Vec<(String, Uuid)>,
}

static SHARED: std::sync::Mutex<Option<Shared>> = std::sync::Mutex::new(None);

/// Runs `f` on the account's Wardrobe. Never call it from inside itself.
pub fn with<R>(f: impl FnOnce(&mut Shared) -> R) -> R {
    let mut guard = SHARED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    f(guard.get_or_insert_with(|| Shared {
        wardrobe: Wardrobe::in_memory(),
        ..Shared::default()
    }))
}

/// Opens the files of the account that logs in; replaces the Wardrobe of a
/// previous account. `None`: in memory (the demo).
pub fn open(files: Option<(PathBuf, PathBuf)>) {
    // the pictures the user chose, next to the account's file
    let pictures = files
        .as_ref()
        .and_then(|(_, account)| account.parent())
        .map(|folder| folder.join(PICTURES_FOLDER));
    // the logos the user gave their stores, next to the shared catalogue
    let logos = files
        .as_ref()
        .and_then(|(catalogue, _)| catalogue.parent())
        .map(|folder| folder.join(LOGOS_FOLDER));
    // the previous account's storage writes what it still owes before the
    // new one reads: a login again to the same account reads its last
    // change. On a thread of its own, which the new storage's wait for: a
    // slow disk or a held file does not hold the login
    let previous = SHARED.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
    let after = previous.map(|previous| {
        let (running, ended) = crossbeam_channel::bounded::<()>(0);
        let closing = std::thread::Builder::new().name("aurora-wardrobe-previous".into()).spawn(move || {
            drop(previous);
            drop(running);
        });
        if let Err(error) = closing {
            // (the storage was dropped here, its saves made)
            log::warn!("Cannot close the previous Wardrobe in the background: {error}");
        }
        ended
    });
    let wardrobe = match files {
        Some((catalogue, account)) => Wardrobe::load(catalogue, account, after),
        None => Wardrobe::in_memory(),
    };
    let mut guard = SHARED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard = Some(Shared {
        wardrobe,
        pictures,
        logos,
        ..Shared::default()
    });
}

/// How long the exit waits for the last saves.
const EXIT_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// The viewer closes: what is still to be written is, and a refused save is
/// tried once more (`save_retry::write_latest`). A static is never dropped,
/// so the exit asks for it; a disk that does not answer keeps the viewer
/// `EXIT_WAIT` at most.
pub fn save_before_exit() {
    let last = SHARED.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
    let Some(last) = last else { return };
    let (running, ended) = crossbeam_channel::bounded::<()>(0);
    let closing = std::thread::Builder::new().name("aurora-wardrobe-exit".into()).spawn(move || {
        // (its storage waits for its threads)
        drop(last);
        drop(running);
    });
    if closing.is_ok() && matches!(ended.recv_timeout(EXIT_WAIT), Err(crossbeam_channel::RecvTimeoutError::Timeout)) {
        log::warn!("The Wardrobe's last saves did not finish before the exit");
    }
}

#[cfg(test)]
mod tests;
