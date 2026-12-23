use super::*;
use crate::ui::toolbar::items::target;
use crate::world::env_select::SettingsKind;
use crate::world::inventory::actions::{FULL, MODIFY};
use aurora_net::inventory::{InvFolder, InvItem};

const LANDMARKS: i32 = 3;
const SETTINGS: i32 = 56;

/// One account's inventory: the ids of its folders and items start at
/// `base`, so that two accounts share no id, and its Landmarks folder has
/// the name `landmarks`.
struct Account {
    inv: Inventory,
    base: u128,
}

const ROOT: u128 = 1;
const LANDMARKS_FOLDER: u128 = 2;
const SHOPS: u128 = 3;
const SETTINGS_FOLDER: u128 = 4;
const TRASH_FOLDER: u128 = 5;
const MINE: u128 = 6;
const LIBRARY: u128 = 7;
const LIBRARY_LANDMARKS: u128 = 8;
const SHOP: u128 = 0x20;
const DUSK: u128 = 0x21;

impl Account {
    fn new(base: u128, landmarks: &str) -> Self {
        let id = |n: u128| Uuid::from_u128(base + n);
        let mut inv = Inventory {
            owner: id(0xa6e),
            root: id(ROOT),
            lib_root: id(LIBRARY),
            ..Default::default()
        };
        let folder = |n: u128, parent: u128, name: &str, kind: i32| InvFolder {
            id: id(n),
            parent: if parent == 0 { Uuid::nil() } else { id(parent) },
            name: name.into(),
            type_default: kind,
            ..Default::default()
        };
        inv.add_folders(
            vec![
                folder(ROOT, 0, "My Inventory", 8),
                folder(LANDMARKS_FOLDER, ROOT, landmarks, LANDMARKS),
                folder(SHOPS, LANDMARKS_FOLDER, "Shops", -1),
                folder(SETTINGS_FOLDER, ROOT, "Settings", SETTINGS),
                folder(TRASH_FOLDER, ROOT, "Trash", 14),
                folder(MINE, ROOT, "Mine", -1),
            ],
            false,
        );
        inv.add_folders(
            vec![
                folder(LIBRARY, 0, "Library", 8),
                folder(LIBRARY_LANDMARKS, LIBRARY, "Landmarks", LANDMARKS),
            ],
            true,
        );
        let mut account = Self { inv, base };
        account.add(SHOP, SHOPS, "The shop", 3, 0);
        account.add(DUSK, SETTINGS_FOLDER, "Dusk", 56, 0);
        account.read_all();
        account
    }

    fn id(&self, n: u128) -> Uuid {
        Uuid::from_u128(self.base + n)
    }

    /// The asset of the item `n`: each account's own.
    fn asset(&self, n: u128) -> Uuid {
        Uuid::from_u128(self.base + n + 0x1000)
    }

    /// An item the account may not modify: one whose button names a place.
    fn item(&self, n: u128, parent: u128, name: &str, asset_type: i32, flags: u32) -> InvItem {
        InvItem {
            id: self.id(n),
            parent: self.id(parent),
            name: name.into(),
            asset_type,
            asset_id: self.asset(n),
            flags,
            owner: self.inv.owner,
            base_mask: FULL,
            owner_mask: FULL & !MODIFY,
            created_at: n as i64,
            ..Default::default()
        }
    }

    fn add(&mut self, n: u128, parent: u128, name: &str, asset_type: i32, flags: u32) {
        let item = self.item(n, parent, name, asset_type, flags);
        self.inv.add_items(vec![item]);
    }

    /// Every folder read: what is not in it is missing, not on its way.
    fn read_all(&mut self) {
        let items: Vec<(Uuid, Uuid)> = self.inv.items.values().map(|item| (item.id, item.parent)).collect();
        for folder in self.inv.folders.values_mut() {
            folder.state = FetchState::Fetched;
            folder.items = items
                .iter()
                .filter(|(_, parent)| *parent == folder.info.id)
                .map(|(id, _)| *id)
                .collect();
        }
        self.inv.generation += 1;
    }

    fn place(&self, n: u128) -> Place {
        of(&self.inv, self.id(n)).expect("a place")
    }
}

fn shop() -> Place {
    Place {
        system: Some(LANDMARKS),
        folders: vec!["Landmarks".into(), "Shops".into()],
        name: "The shop".into(),
        ..Default::default()
    }
}

#[test]
fn a_place_is_the_folders_and_the_name_of_the_entry() {
    let mut account = Account::new(0x100, "Landmarks");
    assert_eq!(account.place(SHOP), shop());
    // a system folder is found by its type: its name is kept for the eye
    assert_eq!(
        account.place(DUSK),
        Place {
            system: Some(SETTINGS),
            folders: vec!["Settings".into()],
            name: "Dusk".into(),
            ..Default::default()
        }
    );
    // an entry of the root, of a folder of the user's and of the Library
    account.add(0x30, ROOT, "Home", 3, 0);
    account.add(0x31, MINE, "Home", 3, 0);
    account.add(0x32, LIBRARY_LANDMARKS, "Welcome", 3, 0);
    assert_eq!(
        account.place(0x30),
        Place {
            name: "Home".into(),
            ..Default::default()
        }
    );
    assert_eq!(
        account.place(0x31),
        Place {
            folders: vec!["Mine".into()],
            name: "Home".into(),
            ..Default::default()
        }
    );
    // the Library's folders are no system folders of the agent's
    assert_eq!(
        account.place(0x32),
        Place {
            library: true,
            folders: vec!["Landmarks".into()],
            name: "Welcome".into(),
            ..Default::default()
        }
    );
    // nothing for what is not an item, hangs from no root, or has no name
    assert_eq!(of(&account.inv, account.id(SHOPS)), None);
    assert_eq!(of(&account.inv, account.id(0x999)), None);
    let stray = InvFolder {
        id: account.id(0x90),
        name: "Stray".into(),
        type_default: -1,
        ..Default::default()
    };
    account.inv.add_folders(vec![stray], false);
    account.add(0x33, 0x90, "Lost", 3, 0);
    assert_eq!(of(&account.inv, account.id(0x33)), None);
    account.add(0x34, ROOT, "", 3, 0);
    assert_eq!(of(&account.inv, account.id(0x34)), None);
}

#[test]
fn a_place_too_deep_makes_no_button() {
    let mut account = Account::new(0x100, "Landmarks");
    let mut parent = MINE;
    let mut folders = Vec::new();
    for depth in 0..MAX_DEPTH as u128 {
        let id = 0x200 + depth;
        folders.push(InvFolder {
            id: account.id(id),
            parent: account.id(parent),
            name: format!("Level {depth}"),
            type_default: -1,
            ..Default::default()
        });
        parent = id;
    }
    account.inv.add_folders(folders, false);
    // MAX_DEPTH folders under "Mine": one too many
    account.add(0x40, parent, "Deep", 3, 0);
    assert_eq!(of(&account.inv, account.id(0x40)), None);
    // one level up, as deep as a place goes
    account.add(0x41, 0x200 + MAX_DEPTH as u128 - 2, "Deep", 3, 0);
    let place = account.place(0x41);
    assert_eq!(place.folders.len(), MAX_DEPTH);
    assert!(valid(&command(What::Landmark, &place), &place));
}

#[test]
fn a_command_is_made_of_the_place_and_names_no_asset() {
    let account = Account::new(0x100, "Landmarks");
    let place = account.place(SHOP);
    let key = command(What::Landmark, &place);
    assert!(
        key.starts_with("item:landmark:at-") && key.len() == "item:landmark:at-".len() + 16,
        "{key}"
    );
    assert_eq!(what(&key), Some(What::Landmark));
    assert_eq!(target(&key), None, "no asset's button");
    assert!(crate::ui::toolbar::items::is_item(&key));
    assert!(!key.contains(&account.asset(SHOP).to_string()) && !key.contains(&account.id(SHOP).to_string()));
    // the same place, the same command, in another account too
    assert_eq!(command(What::Landmark, &Account::new(0x9000, "Landmarks").place(SHOP)), key);
    // another kind, name, folder, root or system folder: another command
    let others = [
        command(What::Environment(SettingsKind::Sky), &place),
        command(
            What::Landmark,
            &Place {
                name: "The shop ".into(),
                ..place.clone()
            },
        ),
        command(
            What::Landmark,
            &Place {
                folders: vec!["Landmarks".into(), "Shop".into()],
                ..place.clone()
            },
        ),
        command(
            What::Landmark,
            &Place {
                folders: vec!["Landmarks".into()],
                name: "Shops\u{0}The shop".into(),
                ..place.clone()
            },
        ),
        command(
            What::Landmark,
            &Place {
                system: None,
                ..place.clone()
            },
        ),
        command(
            What::Landmark,
            &Place {
                system: None,
                library: true,
                ..place.clone()
            },
        ),
    ];
    for (n, other) in others.iter().enumerate() {
        assert_ne!(*other, key, "{n}");
        assert!(others.iter().filter(|command| *command == other).count() == 1, "{n}");
    }
    assert_eq!(what(&others[0]), Some(What::Environment(SettingsKind::Sky)));
    // nothing else is a place's command
    let tag = key.rsplit_once('-').expect("a tag").1;
    for stray in [
        "inventory".to_owned(),
        format!("item:at-{tag}"),
        format!("item:gesture:at-{tag}"),
        format!("item:landmark:at-{}", &tag[1..]),
        format!("item:landmark:at-{tag}0"),
        format!("item:landmark:at-{}", tag.to_uppercase().replace(char::is_numeric, "A")),
        format!("item:landmark:{tag}"),
        format!("item:landmark:{}", account.asset(SHOP)),
    ] {
        assert_eq!(what(&stray), None, "{stray}");
    }
}

#[test]
fn a_place_is_kept_only_under_its_own_command_and_within_bounds() {
    let place = shop();
    let key = command(What::Landmark, &place);
    assert!(valid(&key, &place));
    // another place's command, or another kind's
    let other = Place {
        name: "Elsewhere".into(),
        ..place.clone()
    };
    assert!(!valid(&key, &other));
    assert!(!valid(&command(What::Environment(SettingsKind::Day), &place), &other));
    assert!(!valid("inventory", &place));
    let own = |place: &Place| valid(&command(What::Landmark, place), place);
    assert!(own(&other));
    for (why, bad) in [
        (
            "no name",
            Place {
                name: String::new(),
                ..place.clone()
            },
        ),
        (
            "a control character",
            Place {
                name: "The\nshop".into(),
                ..place.clone()
            },
        ),
        (
            "a name too long",
            Place {
                name: "x".repeat(MAX_NAME + 1),
                ..place.clone()
            },
        ),
        (
            "a folder without a name",
            Place {
                folders: vec!["Landmarks".into(), String::new()],
                ..place.clone()
            },
        ),
        (
            "too deep",
            Place {
                system: None,
                folders: vec!["Deep".into(); MAX_DEPTH + 1],
                ..place.clone()
            },
        ),
        (
            "a system folder without its name",
            Place {
                folders: Vec::new(),
                ..place.clone()
            },
        ),
        (
            "a system folder of the Library",
            Place {
                library: true,
                ..place.clone()
            },
        ),
        (
            "the root as a step",
            Place {
                system: Some(ROOT_TYPE),
                ..place.clone()
            },
        ),
        (
            "the Trash",
            Place {
                system: Some(TRASH),
                folders: vec!["Trash".into()],
                ..place.clone()
            },
        ),
        (
            "no system folder's type",
            Place {
                system: Some(-1),
                ..place.clone()
            },
        ),
    ] {
        assert!(!own(&bad), "{why}");
    }
    // written and read back as it is, the defaults left out
    let text = serde_json::to_string(&place).expect("written");
    assert_eq!(text, r#"{"system":3,"folders":["Landmarks","Shops"],"name":"The shop"}"#);
    assert_eq!(serde_json::from_str::<Place>(&text).expect("read"), place);
    assert!(serde_json::from_str::<Place>(r#"{"folders":[],"name":"Home","asset":"x"}"#).is_err());
}

/// The root folder's type.
const ROOT_TYPE: i32 = 8;

#[test]
fn each_account_finds_its_own_item_at_the_place() {
    let first = Account::new(0x100, "Landmarks");
    let place = first.place(SHOP);
    assert_eq!(
        find(&first.inv, What::Landmark, &place),
        Found::Item(Kind::Landmark(first.asset(SHOP)))
    );
    // another account: other ids, another asset, its Landmarks folder
    // under another name
    let second = Account::new(0x9000, "My Landmarks");
    assert_ne!(first.asset(SHOP), second.asset(SHOP));
    assert_eq!(
        find(&second.inv, What::Landmark, &place),
        Found::Item(Kind::Landmark(second.asset(SHOP)))
    );
    assert_eq!(
        find(&second.inv, What::Environment(SettingsKind::Sky), &first.place(DUSK)),
        Found::Item(Kind::Environment(second.asset(DUSK), SettingsKind::Sky))
    );
    // an account that has the folders, not the entry
    let mut third = Account::new(0x5000, "Landmarks");
    third.inv.consume_item(third.id(SHOP));
    assert_eq!(find(&third.inv, What::Landmark, &place), Found::Missing);
    // nor the folder
    let lost = Place {
        folders: vec!["Landmarks".into(), "Clubs".into()],
        ..place.clone()
    };
    assert_eq!(find(&first.inv, What::Landmark, &lost), Found::Missing);
    // an entry of that name that does something else is not it
    assert_eq!(find(&first.inv, What::Environment(SettingsKind::Sky), &place), Found::Missing);
    assert_eq!(
        find(&first.inv, What::Environment(SettingsKind::Water), &first.place(DUSK)),
        Found::Missing
    );
    // a system folder the account does not have
    let mut bare = Account::new(0x7000, "Landmarks");
    bare.inv.folders.remove(&bare.id(SETTINGS_FOLDER));
    bare.inv.generation += 1;
    assert_eq!(
        find(&bare.inv, What::Environment(SettingsKind::Sky), &first.place(DUSK)),
        Found::Missing
    );
}

#[test]
fn a_folder_not_read_yet_is_no_missing_item() {
    let mut account = Account::new(0x100, "Landmarks");
    let place = account.place(SHOP);
    // before the login's folders
    assert_eq!(find(&Inventory::default(), What::Landmark, &place), Found::Loading);
    // the folder known, its items not read
    account.inv.consume_item(account.id(SHOP));
    let shops = account.id(SHOPS);
    account.inv.folders.get_mut(&shops).expect("Shops").state = FetchState::Unknown;
    assert_eq!(find(&account.inv, What::Landmark, &place), Found::Loading);
    account.inv.folders.get_mut(&shops).expect("Shops").state = FetchState::Fetching;
    assert_eq!(find(&account.inv, What::Landmark, &place), Found::Loading);
    // read, and empty
    account.read_all();
    assert_eq!(find(&account.inv, What::Landmark, &place), Found::Missing);
    // an entry found in a folder half known is found all the same
    account.add(SHOP, SHOPS, "The shop", 3, 0);
    account.read_all();
    account.inv.folders.get_mut(&shops).expect("Shops").state = FetchState::Fetching;
    assert_eq!(
        find(&account.inv, What::Landmark, &place),
        Found::Item(Kind::Landmark(account.asset(SHOP)))
    );
}

#[test]
fn homonyms_are_followed_and_the_newest_entry_answers() {
    let mut account = Account::new(0x100, "Landmarks");
    let place = account.place(SHOP);
    // a second "Shops" beside the first, which holds another "The shop",
    // and a third one, empty
    let folder = |n: u128| InvFolder {
        id: account.id(n),
        parent: account.id(LANDMARKS_FOLDER),
        name: "Shops".into(),
        type_default: -1,
        ..Default::default()
    };
    let twins = vec![folder(0x50), folder(0x51)];
    account.inv.add_folders(twins, false);
    account.read_all();
    assert_eq!(
        find(&account.inv, What::Landmark, &place),
        Found::Item(Kind::Landmark(account.asset(SHOP)))
    );
    // the first one emptied: the entry of the second answers
    account.inv.consume_item(account.id(SHOP));
    account.add(0x60, 0x50, "The shop", 3, 0);
    account.read_all();
    assert_eq!(
        find(&account.inv, What::Landmark, &place),
        Found::Item(Kind::Landmark(account.asset(0x60)))
    );
    // two entries of the name in one folder: the newest, then the
    // smallest id
    account.add(0x61, 0x50, "The shop", 3, 0);
    account.read_all();
    assert_eq!(
        find(&account.inv, What::Landmark, &place),
        Found::Item(Kind::Landmark(account.asset(0x61)))
    );
    let mut twin = account.item(0x5f, 0x50, "The shop", 3, 0);
    twin.created_at = 0x61;
    account.inv.add_items(vec![twin]);
    account.read_all();
    assert_eq!(
        find(&account.inv, What::Landmark, &place),
        Found::Item(Kind::Landmark(account.asset(0x5f)))
    );
    // a homonym not read yet, and no entry elsewhere: not missing yet
    for n in [0x5f, 0x60, 0x61] {
        account.inv.consume_item(account.id(n));
    }
    account.read_all();
    assert_eq!(find(&account.inv, What::Landmark, &place), Found::Missing);
    let unread = account.id(0x51);
    account.inv.folders.get_mut(&unread).expect("the third").state = FetchState::Unknown;
    assert_eq!(find(&account.inv, What::Landmark, &place), Found::Loading);
}

#[test]
fn a_link_at_the_place_stands_for_its_original_and_the_trash_holds_nothing() {
    let mut account = Account::new(0x100, "Landmarks");
    // a link in "Mine", named as its original elsewhere
    let link = InvItem {
        asset_id: account.id(SHOP),
        ..account.item(0x70, MINE, "The shop", 24, 0)
    };
    account.inv.add_items(vec![link]);
    account.read_all();
    let place = account.place(0x70);
    assert_eq!(place.folders, ["Mine"]);
    assert_eq!(
        find(&account.inv, What::Landmark, &place),
        Found::Item(Kind::Landmark(account.asset(SHOP)))
    );
    // its original thrown away: nothing to act on
    let mut binned = account.inv.items[&account.id(SHOP)].clone();
    binned.parent = account.id(TRASH_FOLDER);
    account.inv.add_items(vec![binned]);
    account.read_all();
    assert_eq!(find(&account.inv, What::Landmark, &place), Found::Missing);
    // and the Trash is no place, by its name either
    let trash = Place {
        folders: vec!["Trash".into()],
        name: "The shop".into(),
        ..Default::default()
    };
    assert_eq!(find(&account.inv, What::Landmark, &trash), Found::Missing);
}

#[test]
fn a_search_opens_a_bounded_number_of_folders() {
    let mut account = Account::new(0x100, "Landmarks");
    // "A" holds 20 folders "A", each of them 20 folders "A": 421 folders on
    // the way of a place three levels deep
    let mut folders = Vec::new();
    let mut next = 0x1_0000u128;
    let mut level = vec![MINE];
    for _ in 0..3 {
        let mut below = Vec::new();
        for parent in &level {
            let count = if *parent == MINE { 1 } else { 20 };
            for _ in 0..count {
                next += 1;
                folders.push(InvFolder {
                    id: account.id(next),
                    parent: account.id(*parent),
                    name: "A".into(),
                    type_default: -1,
                    ..Default::default()
                });
                below.push(next);
            }
        }
        level = below;
    }
    let last = *level.last().expect("a leaf");
    account.inv.add_folders(folders, false);
    account.add(0x80, last, "Far", 3, 0);
    account.read_all();
    let place = account.place(0x80);
    assert_eq!(place.folders, ["Mine", "A", "A", "A"]);
    // the entry is in the last leaf by id order: past what one search opens
    assert_eq!(find(&account.inv, What::Landmark, &place), Found::Missing);
}

#[test]
fn the_folder_shown_is_the_path_it_was_dropped_with() {
    assert_eq!(folder(&shop()), "Landmarks / Shops");
    assert_eq!(
        folder(&Place {
            name: "Home".into(),
            ..Default::default()
        }),
        aurora_i18n::tr!("common-my-inventory")
    );
    assert_eq!(
        folder(&Place {
            library: true,
            folders: vec!["Landmarks".into()],
            name: "Welcome".into(),
            ..Default::default()
        }),
        format!("{} / Landmarks", aurora_i18n::tr!("common-library"))
    );
    assert_eq!(
        folder(&Place {
            library: true,
            name: "Welcome".into(),
            ..Default::default()
        }),
        aurora_i18n::tr!("common-library")
    );
}

#[test]
fn the_place_offered_goes_to_its_own_command_only() {
    let place = shop();
    let key = command(What::Landmark, &place);
    assert_eq!(offered(&key), None);
    offer(&key, place.clone());
    assert_eq!(offered(&key), Some(place.clone()));
    assert_eq!(offered("item:landmark:at-0000000000000000"), None);
    // the next drag's replaces it
    let other = Place {
        name: "Elsewhere".into(),
        ..place
    };
    let other_key = command(What::Landmark, &other);
    offer(&other_key, other.clone());
    assert_eq!(offered(&key), None);
    assert_eq!(offered(&other_key), Some(other));
}

/// A measurement, run by hand:
/// `cargo test --workspace a_search_in_a_large_folder_is_timed -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement, not a check"]
fn a_search_in_a_large_folder_is_timed() {
    let mut account = Account::new(0x100, "Landmarks");
    let items: Vec<InvItem> = (0..5000u128)
        .map(|n| account.item(0x10_0000 + n, SHOPS, &format!("Place {n}"), 3, 0))
        .collect();
    account.inv.add_items(items);
    account.read_all();
    let places: Vec<Place> = (0..20u128).map(|n| account.place(0x10_0000 + n * 250 + 249)).collect();
    let started = std::time::Instant::now();
    let rounds = 200;
    for _ in 0..rounds {
        for place in &places {
            assert!(matches!(find(&account.inv, What::Landmark, place), Found::Item(_)));
        }
    }
    let each = started.elapsed() / (rounds * places.len() as u32);
    println!("one search among 5000 entries: {each:?}; 20 buttons: {:?}", each * 20);
}
