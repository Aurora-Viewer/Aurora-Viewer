//! Cards applied to a folder: matching, trust, precedence, copies, undo
//! (docs/WARDROBE.md, sections 6 and 7).

use super::card::{self, Card};
use super::categories::{ASSET_OBJECT, OTHER, Part, Tag};
use super::matching::{self, Groups, Plan, fold, hud_stem, slug};
use super::store::{CardState, Source, Store};
use super::*;
use aurora_net::inventory::InvItem;

const CREATOR: Uuid = Uuid::from_u128(0xC0);
const STRANGER: Uuid = Uuid::from_u128(0x57);
const CARD: Uuid = Uuid::from_u128(0xCA);

const TEXT: &str = "# Aurora Wardrobe 1
[store]
name = Static Bloom
marketplace = https://marketplace.secondlife.com/stores/1

[pack]
name = Night market set
version = 1.2
event = Moonlit Market

[items]
Oversized band tee = Tops/T-shirt   fits Aster, Nova   picture tee-icon
Band tee HUD = hud-for: Oversized band tee
Fox tail = Body parts/Tail   kit Fox tail   note Fluffy
Ghost = Tops
";

fn object(id: u128, name: &str, creator: Uuid) -> InvItem {
    InvItem {
        id: Uuid::from_u128(id),
        name: name.into(),
        asset_type: ASSET_OBJECT,
        creator,
        asset_id: Uuid::from_u128(id + 0x1000),
        ..InvItem::default()
    }
}

fn folder(creator: Uuid) -> Vec<InvItem> {
    vec![
        object(1, "Oversized Band Tee v1.2", creator),
        object(2, "Band tee HUD", creator),
        object(3, "Fox tail", creator),
        object(4, "Fox tail 2", creator),
        object(5, "Fox tail (short)", creator),
        object(6, "Unrelated thing", creator),
        InvItem {
            id: Uuid::from_u128(7),
            name: "tee-icon".into(),
            asset_type: 0,
            creator,
            ..InvItem::default()
        },
        InvItem {
            id: Uuid::from_u128(8),
            name: "Fox tail".into(),
            asset_type: 24,
            creator,
            ..InvItem::default()
        },
    ]
}

fn planned(wardrobe: &Wardrobe, text: &str, card_creator: Uuid, items: &[InvItem]) -> (Card, Plan) {
    let card = card::parse(text).expect("a card");
    let refs: Vec<&InvItem> = items.iter().collect();
    let plan = matching::plan(&card, CARD, card_creator, "Delivered folder", &refs, &wardrobe.catalogue);
    (card, plan)
}

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

#[test]
fn names_fold_to_tell_copies() {
    assert_eq!(fold("Fox Tail (short) v2.1"), "fox tail");
    assert_eq!(fold("Fox tail 2"), "fox tail");
    assert_eq!(fold("  [Static Bloom] Oversized-Band_Tee  "), "oversized band tee");
    assert_eq!(fold("[HUD]"), "hud");
    assert_eq!(fold("2024"), "2024");
    assert_eq!(hud_stem("Sora head [HUD]").as_deref(), Some("sora head"));
    assert_eq!(hud_stem("Sora head"), None);
    assert_eq!(hud_stem("HUD"), None);
    // the stem folds as the item's own name does
    assert_eq!(
        hud_stem("[Brand] Sora head HUD").as_deref(),
        Some(fold("[Brand] Sora head").as_str())
    );
    assert_eq!(hud_stem("Sora head HUD (red)").as_deref(), Some(fold("Sora head (red)").as_str()));
    assert_eq!(hud_stem("Sora head – HUD v2").as_deref(), Some("sora head"));
    assert_eq!(hud_stem("[Brand] HUD").as_deref(), Some("brand"));
    assert!(!matching::names_hud("Shudder dress"));
    assert_eq!(slug("Night market set v1.2"), "night-market-set");
    assert_eq!(slug("!!!"), "unnamed");
}

#[test]
fn a_card_binds_the_items_of_its_folder_and_their_copies() {
    let wardrobe = Wardrobe::in_memory();
    let (card, plan) = planned(&wardrobe, TEXT, CREATOR, &folder(CREATOR));
    assert!(plan.trusted);
    assert_eq!(plan.items_creator, Some(CREATOR));
    assert_eq!(plan.pack_key, format!("{CREATOR}/night-market-set"));
    assert_eq!(plan.matched, vec![(0, vec![id(1)]), (1, vec![id(3), id(4), id(5)])]);
    // the HUD line finds its item and names the tee's line; the link is not bound
    assert_eq!(plan.huds, vec![(0, vec![id(2)], Some(0))]);
    assert_eq!(plan.pictures.get(&0), Some(&id(7)));
    assert_eq!(plan.skipped, vec!["Ghost".to_owned()]);
    assert_eq!(plan.unnamed, 1);
    assert_eq!(plan.item_count(), 4);
    assert_eq!(card.items.len(), 3);
}

#[test]
fn a_trusted_card_fills_the_catalogue_and_undo_puts_everything_back() {
    let mut wardrobe = Wardrobe::in_memory();
    let (card, plan) = planned(&wardrobe, TEXT, CREATOR, &folder(CREATOR));
    let embedded = vec![("Fox tail".to_owned(), id(0x1003))];
    let done = wardrobe.change(true, |txn| matching::apply(txn, &card, &plan, Groups::ALL, &embedded));
    assert_eq!(done.store.as_deref(), Some("Static Bloom"));
    assert_eq!((done.added, done.updated), (4, 0));
    let store = &wardrobe.catalogue.stores[&CREATOR];
    assert_eq!((store.source, store.card_version.as_deref()), (Source::Card, Some("1.2")));
    let tee = wardrobe.entry(id(1)).expect("tee");
    assert_eq!(tee.categories(), [Tag::new("tops", "t-shirt")]);
    assert_eq!(tee.fits(), ["Aster".to_owned(), "Nova".to_owned()]);
    assert_eq!(tee.event(), Some("Moonlit Market"));
    assert_eq!(tee.version(), Some("1.2"));
    assert_eq!(tee.store.map(|s| s.name.as_str()), Some("Static Bloom"));
    assert_eq!(tee.product.map(|p| p.huds.clone()), Some(vec!["Band tee HUD".to_owned()]));
    assert_eq!(tee.binding.picture, Some(id(7)));
    assert!(tee.binding.new);
    // the HUD is not a Wardrobe item of its own
    assert!(wardrobe.entry(id(2)).is_none());
    // the three tails are copies of one product, which is a kit
    let tail = wardrobe.entry(id(4)).expect("tail");
    assert_eq!(tail.kit(), ["Fox tail".to_owned()]);
    assert_eq!(tail.part(), Part::Tail);
    assert_eq!(tail.note(), Some("Fluffy"));
    assert_eq!(tail.product.map(|p| p.asset_ids.clone()), Some(vec![id(0x1003)]));
    let copies = wardrobe.copies();
    assert_eq!(copies[format!("{CREATOR}/night-market-set/fox-tail").as_str()].len(), 3);
    assert_eq!(wardrobe.catalogue.kits_known.len(), 1);
    assert_eq!(
        wardrobe.account.cards[&CARD],
        CardState::Applied {
            version: Some("1.2".into())
        }
    );

    assert!(wardrobe.undo());
    assert!(wardrobe.catalogue.stores.is_empty() && wardrobe.catalogue.packs.is_empty() && wardrobe.catalogue.products.is_empty());
    assert!(wardrobe.catalogue.kits_known.is_empty());
    assert!(wardrobe.account.bindings.is_empty() && wardrobe.account.cards.is_empty());
    assert!(!wardrobe.undo());
}

#[test]
fn a_card_by_someone_else_is_not_trusted_and_claims_no_store() {
    let mut wardrobe = Wardrobe::in_memory();
    let (card, plan) = planned(&wardrobe, TEXT, STRANGER, &folder(CREATOR));
    assert!(!plan.trusted);
    assert_eq!(plan.items_creator, Some(CREATOR));
    let done = wardrobe.change(true, |txn| {
        matching::apply(txn, &card, &plan, Groups::ALL, &[(String::from("Fox tail"), id(0x1003))])
    });
    assert_eq!(done.store, None);
    assert!(wardrobe.catalogue.stores.is_empty());
    let tee = wardrobe.entry(id(1)).expect("tee");
    assert_eq!(tee.product.map(|p| p.trusted), Some(false));
    assert_eq!(tee.pack.map(|p| p.source), Some(Source::User));
    // no asset id is recorded from a stranger's card
    assert!(wardrobe.catalogue.products.values().all(|p| p.asset_ids.is_empty()));

    // items by two creators: nobody's card is trusted
    let mut mixed = folder(CREATOR);
    mixed[2].creator = STRANGER;
    let (_, plan) = planned(&wardrobe, TEXT, CREATOR, &mixed);
    assert!(!plan.trusted);
    assert_eq!(plan.items_creator, None);
}

#[test]
fn the_creators_record_is_never_replaced_by_someone_elses_card() {
    let mut wardrobe = Wardrobe::in_memory();
    let items = folder(CREATOR);
    let (card, plan) = planned(&wardrobe, TEXT, CREATOR, &items);
    wardrobe.change(true, |txn| matching::apply(txn, &card, &plan, Groups::ALL, &[]));
    let other = TEXT.replace("Tops/T-shirt", "Bottoms/Skirt").replace("Moonlit Market", "Elsewhere");
    let (card, plan) = planned(&wardrobe, &other, STRANGER, &items);
    wardrobe.change(true, |txn| matching::apply(txn, &card, &plan, Groups::ALL, &[]));
    let tee = wardrobe.entry(id(1)).expect("tee");
    assert_eq!(tee.categories(), [Tag::new("tops", "t-shirt")]);
    assert_eq!(tee.event(), Some("Moonlit Market"));
}

#[test]
fn the_users_values_win_card_after_card() {
    let mut wardrobe = Wardrobe::in_memory();
    let items = folder(CREATOR);
    let (card, plan) = planned(&wardrobe, TEXT, CREATOR, &items);
    wardrobe.change(true, |txn| matching::apply(txn, &card, &plan, Groups::ALL, &[]));
    wardrobe.change(false, |txn| {
        let binding = txn.binding(id(1));
        binding.categories = Some(vec![Tag::new("full-body", "costume")]);
        binding.fits = Some(vec!["Nova".into()]);
        binding.note = Some("Mine".into());
        binding.picture = Some(id(99));
        binding.picture_by_user = true;
        binding.new = false;
    });
    // a small edit is not undoable: the stack still holds the card alone
    let newer = TEXT.replace("version = 1.2", "version = 1.3").replace("Tops/T-shirt", "Tops/Shirt");
    let (card, plan) = planned(&wardrobe, &newer, CREATOR, &items);
    let done = wardrobe.change(true, |txn| matching::apply(txn, &card, &plan, Groups::ALL, &[]));
    assert_eq!((done.added, done.updated), (0, 4));
    let tee = wardrobe.entry(id(1)).expect("tee");
    assert_eq!(tee.categories(), [Tag::new("full-body", "costume")]);
    assert_eq!(tee.fits(), ["Nova".to_owned()]);
    assert_eq!(tee.note(), Some("Mine"));
    assert_eq!(tee.binding.picture, Some(id(99)));
    assert!(!tee.binding.new);
    // the record itself follows the newest card
    assert_eq!(tee.product.map(|p| p.categories.clone()), Some(vec![Tag::new("tops", "shirt")]));
    assert_eq!(tee.version(), Some("1.3"));
    // an edited copy keeps its own values: the other tails are untouched
    wardrobe.change(false, |txn| {
        txn.binding(id(4)).categories = Some(vec![Tag::new("accessories", OTHER)])
    });
    assert_eq!(wardrobe.entry(id(4)).expect("copy").part(), Part::Other);
    assert_eq!(wardrobe.entry(id(3)).expect("original").part(), Part::Tail);
}

#[test]
fn an_older_card_leaves_the_pack_alone() {
    let mut wardrobe = Wardrobe::in_memory();
    let items = folder(CREATOR);
    let (card, plan) = planned(&wardrobe, TEXT, CREATOR, &items);
    wardrobe.change(true, |txn| matching::apply(txn, &card, &plan, Groups::ALL, &[]));
    let older = TEXT.replace("version = 1.2", "version = 1.1").replace("Tops/T-shirt", "Tops/Vest");
    let (card, plan) = planned(&wardrobe, &older, CREATOR, &items);
    assert!(plan.stale);
    wardrobe.change(true, |txn| matching::apply(txn, &card, &plan, Groups::ALL, &[]));
    assert_eq!(wardrobe.entry(id(1)).expect("tee").categories(), [Tag::new("tops", "t-shirt")]);
    assert_eq!(
        wardrobe.catalogue.packs.values().next().and_then(|p| p.version.as_deref()),
        Some("1.2")
    );
}

#[test]
fn only_the_chosen_groups_apply() {
    let mut wardrobe = Wardrobe::in_memory();
    let (card, plan) = planned(&wardrobe, TEXT, CREATOR, &folder(CREATOR));
    let groups = Groups {
        store: false,
        items: true,
        pack: false,
    };
    assert_eq!(groups.count(), 1);
    wardrobe.change(true, |txn| matching::apply(txn, &card, &plan, groups, &[]));
    assert!(wardrobe.catalogue.stores.is_empty());
    let tee = wardrobe.entry(id(1)).expect("tee");
    // the pack exists by its name alone, without its event
    assert_eq!(tee.pack.map(|p| p.name.as_str()), Some("Night market set"));
    assert_eq!(tee.event(), None);
}

#[test]
fn the_creators_card_replaces_a_store_the_user_linked() {
    let mut wardrobe = Wardrobe::in_memory();
    wardrobe.change(false, |txn| {
        txn.set_store(Store {
            key: CREATOR,
            name: "My guess".into(),
            source: Source::User,
            ..Store::default()
        });
    });
    let (card, plan) = planned(&wardrobe, TEXT, CREATOR, &folder(CREATOR));
    let done = wardrobe.change(true, |txn| matching::apply(txn, &card, &plan, Groups::ALL, &[]));
    assert!(done.replaced_user_store);
    assert_eq!(wardrobe.catalogue.stores[&CREATOR].name, "Static Bloom");
    assert!(wardrobe.undo());
    assert_eq!(wardrobe.catalogue.stores[&CREATOR].name, "My guess");
}

#[test]
fn a_renamed_copy_binds_by_its_asset_or_by_the_users_word() {
    let mut wardrobe = Wardrobe::in_memory();
    let items = folder(CREATOR);
    let (card, plan) = planned(&wardrobe, TEXT, CREATOR, &items);
    wardrobe.change(true, |txn| {
        matching::apply(txn, &card, &plan, Groups::ALL, &[("Fox tail".into(), id(0x1003))])
    });
    // an untouched copy under another name: same asset
    let mut renamed = object(20, "My favourite", CREATOR);
    renamed.asset_id = id(0x1003);
    // an edited copy: a new asset, a name beyond the fold
    let edited = object(21, "Stubby", CREATOR);
    let all = [&renamed, &edited];
    assert_eq!(wardrobe.change(true, |txn| matching::rebind_by_asset(txn, &all)), 1);
    assert_eq!(
        wardrobe.entry(id(20)).and_then(|e| e.product.map(|p| p.name.clone())).as_deref(),
        Some("Fox tail")
    );
    assert!(wardrobe.entry(id(21)).is_none());
    assert!(wardrobe.change(true, |txn| matching::same_product(txn, &edited, &items[2])));
    assert_eq!(wardrobe.entry(id(21)).expect("edited").kit(), ["Fox tail".to_owned()]);
    assert_eq!(wardrobe.copies()[format!("{CREATOR}/night-market-set/fox-tail").as_str()].len(), 5);
    // another creator's item is another product: nothing is joined, and
    // no store passes from one creator to the other
    let foreign = object(22, "Fox tail", STRANGER);
    assert!(!wardrobe.change(true, |txn| matching::same_product(txn, &foreign, &items[2])));
    assert!(!wardrobe.contains(&id(22)));
    // an item that is not in the Wardrobe has nothing to share
    assert!(!wardrobe.change(true, |txn| matching::same_product(txn, &edited, &items[5])));
    // two items no card describes become one product of the user's own
    let (first, second) = (object(30, "Plain cap", CREATOR), object(31, "Plain cap (blue)", CREATOR));
    wardrobe.change(false, |txn| txn.binding(id(30)).sorted = vec![Tag::new("accessories", "hat")]);
    assert!(wardrobe.change(true, |txn| matching::same_product(txn, &second, &first)));
    let key = wardrobe
        .entry(id(30))
        .and_then(|e| e.product.map(|p| p.key.clone()))
        .expect("a product");
    assert_eq!(wardrobe.copies()[key.as_str()].len(), 2);
    assert_eq!(wardrobe.entry(id(31)).expect("copy").categories(), [Tag::new("accessories", "hat")]);
    assert!(!wardrobe.catalogue.products[&key].trusted);
    // and apart again, each keeping its category
    wardrobe.change(true, |txn| matching::separate(txn, id(31)));
    assert_eq!(wardrobe.entry(id(31)).and_then(|e| e.product.map(|p| p.key.clone())), None);
    assert_eq!(wardrobe.entry(id(31)).expect("copy").categories(), [Tag::new("accessories", "hat")]);
    // two items of one creator and one name are not one product: each
    // makes its own when a copy joins it
    let (other, blue) = (object(32, "Plain cap", CREATOR), object(33, "Plain cap (red)", CREATOR));
    wardrobe.change(false, |txn| {
        txn.binding(id(32)).sorted = vec![Tag::new("accessories", "hat")];
        txn.binding(id(33)).sorted = vec![Tag::new("tops", "shirt")];
    });
    assert!(wardrobe.change(true, |txn| matching::same_product(txn, &blue, &other)));
    let theirs = wardrobe
        .entry(id(32))
        .and_then(|e| e.product.map(|p| p.key.clone()))
        .expect("a product");
    assert_ne!(theirs, key);
    assert_eq!(wardrobe.copies()[theirs.as_str()].len(), 2);
    // apart again, it keeps the category it showed, not the one Auto-sort
    // had given it before
    assert_eq!(wardrobe.entry(id(33)).expect("copy").categories(), [Tag::new("accessories", "hat")]);
    wardrobe.change(true, |txn| matching::separate(txn, id(33)));
    assert_eq!(wardrobe.entry(id(33)).expect("copy").categories(), [Tag::new("accessories", "hat")]);
    // removing an item from the Wardrobe removes its binding only
    wardrobe.change(true, |txn| txn.remove_binding(id(21)));
    assert!(!wardrobe.contains(&id(21)));
    assert!(wardrobe.undo());
    assert!(wardrobe.contains(&id(21)));
}

/// The part of a kit follows its category while none is said: a new
/// category is a new index. A favourite is not.
#[test]
fn the_index_follows_the_category_of_a_kit() {
    let mut wardrobe = Wardrobe::in_memory();
    wardrobe.change(false, |txn| {
        let binding = txn.binding(id(1));
        binding.kit = Some(vec!["Aster".into()]);
        binding.categories = Some(vec![Tag::new("body-parts", "mesh-body")]);
    });
    let before = wardrobe.index_key();
    wardrobe.change(false, |txn| txn.binding(id(1)).favorite = true);
    assert_eq!(wardrobe.index_key(), before);
    wardrobe.change(false, |txn| {
        txn.binding(id(1)).categories = Some(vec![Tag::new("heads", "mesh-head")])
    });
    assert_ne!(wardrobe.index_key(), before);
}

/// A HUD without the word in its name is known once it was worn: it does
/// not count as another product of its folder, and is found by that.
#[test]
fn a_remembered_hud_is_not_another_product_of_its_folder() {
    let parent = id(900);
    let mut inv = crate::world::inventory::Inventory {
        root: id(899),
        ..Default::default()
    };
    for (folder, name) in [(inv.root, "My inventory"), (parent, "Sora")] {
        inv.folders.insert(
            folder,
            crate::world::inventory::Folder {
                info: aurora_net::inventory::InvFolder {
                    id: folder,
                    name: name.into(),
                    parent: if folder == parent { id(899) } else { Uuid::nil() },
                    type_default: if folder == parent { -1 } else { 8 },
                    ..Default::default()
                },
                children: if folder == parent { vec![] } else { vec![parent] },
                items: if folder == parent { vec![id(1), id(2)] } else { vec![] },
                state: crate::world::inventory::FetchState::Fetched,
                library: false,
            },
        );
    }
    for item in [object(1, "Sora head", CREATOR), object(2, "Controller", CREATOR)] {
        inv.items.insert(item.id, InvItem { parent, ..item });
    }
    let mut wardrobe = Wardrobe::in_memory();
    wardrobe.change(false, |txn| {
        txn.binding(id(1)).sorted = vec![Tag::new("heads", "mesh-head")];
        txn.account_mut().worn_huds.insert(id(2));
    });
    let mut index = scan::Index::default();
    assert!(index.update(&wardrobe, &inv, &Default::default()));
    assert_eq!(index.huds_of(&id(1)), [id(2)]);
}

#[test]
fn kits_come_from_the_items_that_declare_them() {
    let mut wardrobe = Wardrobe::in_memory();
    let items = folder(CREATOR);
    let (card, plan) = planned(&wardrobe, TEXT, CREATOR, &items);
    wardrobe.change(true, |txn| matching::apply(txn, &card, &plan, Groups::ALL, &[]));
    let refs: Vec<&InvItem> = items.iter().collect();
    let worn = [id(4)].into_iter().collect();
    let kits = fit::kits(&wardrobe, &refs, &worn);
    let tail = kits.find("fox tail").expect("kit");
    assert!(tail.worn && tail.owned);
    assert_eq!(tail.part, Part::Tail);
    assert_eq!(fit::fit(&["Fox tail".to_owned()], &kits), fit::Fit::Fits("Fox tail".into()));
    let none = fit::kits(&wardrobe, &refs, &Default::default());
    assert_eq!(
        fit::fit(&["Fox tail".to_owned()], &none),
        fit::Fit::NotFor {
            kit: "Fox tail".into(),
            part: Part::Tail,
            nothing_worn: true
        }
    );
    // a seeded body is known by name even when nobody owns it
    assert_eq!(none.find("Lara Petite").map(|k| (k.part, k.owned)), Some((Part::Body, false)));
}

#[test]
fn no_store_stands_for_an_unknown_creator() {
    let mut wardrobe = Wardrobe::in_memory();
    wardrobe.change(false, |txn| {
        txn.set_store(Store {
            key: Uuid::nil(),
            name: "Nobody".into(),
            source: Source::User,
            ..Store::default()
        });
        txn.set_store(Store {
            key: CREATOR,
            name: "Static Bloom".into(),
            source: Source::User,
            ..Store::default()
        });
        txn.binding(id(1)).sorted = vec![Tag::new("tops", OTHER)];
    });
    assert_eq!(wardrobe.catalogue.stores.len(), 1);
    let entry = wardrobe.entry(id(1));
    // an item whose creator is not loaded yet shows no store at all
    assert!(wardrobe.store_of(entry.as_ref(), Uuid::nil()).is_none());
    assert!(wardrobe.store_of(entry.as_ref(), STRANGER).is_none());
    assert_eq!(
        wardrobe.store_of(entry.as_ref(), CREATOR).map(|s| s.name.as_str()),
        Some("Static Bloom")
    );
}

#[test]
fn a_store_is_linked_to_one_item_or_to_a_creator() {
    let mut wardrobe = Wardrobe::in_memory();
    let (shop, other) = (id(0x51), id(0x52));
    wardrobe.change(false, |txn| {
        for (key, name) in [(shop, "Velvet Lane"), (other, "North & Ash")] {
            txn.set_store(Store {
                key,
                name: name.into(),
                source: Source::User,
                ..Store::default()
            });
        }
        txn.binding(id(1)).sorted = vec![Tag::new("tops", OTHER)];
        txn.binding(id(2)).sorted = vec![Tag::new("tops", OTHER)];
        // every item of the creator, and one item on its own
        txn.link_creator(CREATOR, Some(shop));
        txn.binding(id(2)).store = Some(other);
        // a link for nobody is refused
        txn.link_creator(Uuid::nil(), Some(shop));
    });
    let name = |w: &Wardrobe, item: u128, creator: Uuid| w.store_of(w.entry(id(item)).as_ref(), creator).map(|s| s.name.clone());
    assert_eq!(name(&wardrobe, 1, CREATOR).as_deref(), Some("Velvet Lane"));
    assert_eq!(name(&wardrobe, 2, CREATOR).as_deref(), Some("North & Ash"));
    // an item whose creator is unknown keeps the store given to it alone
    assert_eq!(name(&wardrobe, 2, Uuid::nil()).as_deref(), Some("North & Ash"));
    assert_eq!(name(&wardrobe, 1, Uuid::nil()), None);
    assert_eq!(name(&wardrobe, 1, STRANGER), None);
    // the links survive the file, and a deleted store leaves none behind
    let again = store::Catalogue::parse(&wardrobe.catalogue.bytes().expect("bytes")).expect("catalogue");
    assert_eq!(again.creator_stores.get(&CREATOR), Some(&shop));
    wardrobe.change(false, |txn| {
        txn.remove_store(shop);
        txn.remove_store(other);
    });
    assert!(wardrobe.catalogue.creator_stores.is_empty());
    assert_eq!(wardrobe.account.bindings[&id(2)].store, None);
    assert_eq!(name(&wardrobe, 1, CREATOR), None);
    // an undone removal puts the store back with its creator's link
    wardrobe.change(true, |txn| {
        txn.set_store(Store {
            key: shop,
            name: "Velvet Lane".into(),
            source: Source::User,
            ..Store::default()
        });
        txn.link_creator(CREATOR, Some(shop));
    });
    wardrobe.change(true, |txn| txn.remove_store(shop));
    assert_eq!(name(&wardrobe, 1, CREATOR), None);
    assert!(wardrobe.undo());
    assert_eq!(name(&wardrobe, 1, CREATOR).as_deref(), Some("Velvet Lane"));
}

#[test]
fn a_large_change_is_undone_whole() {
    let mut wardrobe = Wardrobe::in_memory();
    wardrobe.change(true, |txn| {
        for n in 1..=5000u128 {
            txn.binding(id(n)).sorted = vec![Tag::new("tops", OTHER)];
            // touched again in the same change: undone to before the first
            txn.binding(id(n)).favorite = true;
        }
    });
    assert_eq!(wardrobe.account.bindings.len(), 5000);
    assert!(wardrobe.undo());
    assert!(wardrobe.account.bindings.is_empty());
}

#[test]
fn a_demo_is_the_users_word_then_the_cards_then_the_name() {
    assert!(matching::names_demo("Sora head DEMO") && matching::names_demo("[demo] Band tee"));
    assert!(!matching::names_demo("Demolition boots") && !matching::names_demo("Band tee"));
    let mut wardrobe = Wardrobe::in_memory();
    wardrobe.change(false, |txn| txn.binding(id(1)).sorted = vec![Tag::new("tops", OTHER)]);
    assert!(wardrobe.entry(id(1)).expect("item").demo(true));
    assert!(!wardrobe.entry(id(1)).expect("item").demo(false));
    wardrobe.change(false, |txn| txn.binding(id(1)).demo = Some(false));
    assert!(!wardrobe.entry(id(1)).expect("item").demo(true));
    wardrobe.change(false, |txn| {
        let binding = txn.binding(id(1));
        binding.demo = None;
        binding.part = Some(Part::Ears);
    });
    assert_eq!(wardrobe.entry(id(1)).expect("item").part(), Part::Ears);
}

/// Two viewers of one PC write the same catalogue: each keeps what the
/// other added, and a store one renamed is not named back by the other,
/// which had read its old name.
#[test]
fn two_viewers_keep_each_others_stores() {
    let dir = std::env::temp_dir().join(format!("aurora-wardrobe-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).expect("a folder");
    let path = dir.join("catalogue.json");
    let open = |account: &str| {
        let mut wardrobe = Wardrobe::load(path.clone(), dir.join(account), None);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !wardrobe.ready() && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(20));
            wardrobe.poll();
        }
        assert!(wardrobe.ready());
        wardrobe
    };
    let store = |n: u128, name: &str| Store {
        key: id(n),
        name: name.into(),
        ..Store::default()
    };
    let (mut one, mut two) = (open("one.json"), open("two.json"));
    one.change(false, |txn| txn.set_store(store(1, "Old name")));
    two.change(false, |txn| txn.set_store(store(2, "Second")));
    // (the last saves are made when the storage goes)
    drop((one, two));
    let (mut one, mut two) = (open("one.json"), open("two.json"));
    assert_eq!(one.catalogue.stores.len(), 2);
    one.change(false, |txn| txn.set_store(store(1, "New name")));
    drop(one);
    two.change(false, |txn| txn.set_store(store(3, "Third")));
    drop(two);
    let read = store::Catalogue::parse(&std::fs::read(&path).expect("read back")).expect("a catalogue");
    let names: Vec<&str> = read.stores.values().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["New name", "Second", "Third"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The account file held by another program for longer than one read tries
/// (here one that cannot be read nor kept aside, a folder having that name):
/// the Wardrobe waits for it instead of starting from an empty one, whose
/// next save would replace every category, note and favourite.
#[test]
fn a_file_held_at_login_is_waited_for_and_never_replaced() {
    let dir = std::env::temp_dir().join(format!("aurora-wardrobe-{}", Uuid::new_v4()));
    let path = dir.join("account.json");
    std::fs::create_dir_all(path.with_extension("unreadable.json")).expect("the folder in the copy's place");
    std::fs::write(&path, b"held").expect("the held file");
    let (kept, early) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let mut wardrobe = Wardrobe::load(dir.join("catalogue.json"), path.clone(), None);
    std::thread::sleep(std::time::Duration::from_millis(1600));
    wardrobe.poll();
    assert!(!wardrobe.ready(), "a file that cannot be read is not an empty one");
    // changed meanwhile: it waits for the read, and an item the file
    // already has keeps what is stored
    wardrobe.change(false, |txn| {
        txn.binding(early).favorite = true;
        txn.binding(kept).favorite = true;
    });

    let mut saved = store::Account::default();
    saved.bindings.insert(
        kept,
        store::Binding {
            note: Some("Mine".into()),
            ..store::Binding::default()
        },
    );
    // (in one step: a read meanwhile finds no missing nor half-written file)
    crate::atomic_file::write(&path, &saved.bytes().expect("bytes")).expect("the account file");
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !wardrobe.ready() && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(50));
        wardrobe.poll();
    }
    assert!(wardrobe.ready(), "read once it is free");
    assert_eq!(wardrobe.account.bindings[&kept].note.as_deref(), Some("Mine"));
    // the last save is made when the storage goes
    drop(wardrobe);
    let read = store::Account::parse(&std::fs::read(&path).expect("read back")).expect("an account file");
    assert_eq!(read.bindings[&kept].note.as_deref(), Some("Mine"));
    assert!(read.bindings[&early].favorite);
    let _ = std::fs::remove_dir_all(&dir);
}
