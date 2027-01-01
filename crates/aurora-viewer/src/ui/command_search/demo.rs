//! `AURORA_DEMO_COMMAND_SEARCH_WORLD=<count>`: made-up clothes, things and
//! landmarks for trying the palette offline: "night" and "beach" find
//! something of each. Past 1, `<count>` more items go in, for the speed.

use crate::world::World;
use crate::world::appearance::{self, Action as Wear};
use crate::world::inventory::{FetchState, Folder};
use aurora_net::inventory::{FolderContents, InvFolder, InvItem};
use uuid::Uuid;

/// How many items are asked for besides the small made-up world.
pub(crate) fn asked() -> Option<usize> {
    static ASKED: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    *ASKED.get_or_init(|| {
        let count: usize = std::env::var("AURORA_DEMO_COMMAND_SEARCH_WORLD").ok()?.trim().parse().ok()?;
        (count > 0).then_some(if count == 1 { 0 } else { count })
    })
}

const STYLES: [&str; 10] = [
    "Beach", "Night", "Winter", "Garden", "City", "Vintage", "Silk", "Leather", "Star", "Forest",
];

/// Name, asset type, inventory type, subtype (or attachment point), folder.
const THINGS: [(&str, i32, i32, u32, u128); 30] = [
    ("Dress", 5, 18, 12, 1),
    ("Shirt", 5, 18, 4, 1),
    ("Pants", 5, 18, 5, 1),
    ("Jacket", 5, 18, 8, 1),
    ("Gloves", 5, 18, 9, 1),
    ("Socks", 5, 18, 7, 1),
    ("Tattoo", 5, 18, 14, 1),
    ("Physics", 5, 18, 15, 1),
    ("Shape", 13, 18, 0, 2),
    ("Skin", 13, 18, 1, 2),
    ("Eyes", 13, 18, 3, 2),
    ("Hat", 6, 6, 2, 3),
    ("Sandals", 6, 6, 7, 3),
    ("Sunglasses", 6, 6, 17, 3),
    ("Necklace", 6, 6, 39, 3),
    ("Bracelet", 6, 6, 5, 3),
    ("Bag", 6, 6, 3, 3),
    ("Towel", 6, 6, 0, 4),
    ("Chair", 6, 6, 0, 4),
    ("Lamp", 6, 6, 0, 4),
    ("Table", 6, 6, 0, 4),
    ("House", 6, 6, 0, 4),
    ("Tree", 6, 6, 0, 4),
    ("Photo", 0, 0, 0, 5),
    ("Fabric", 0, 0, 0, 5),
    ("Notes", 7, 7, 0, 6),
    ("Instructions", 7, 7, 0, 6),
    ("Sound", 1, 1, 0, 7),
    ("Script", 10, 10, 0, 7),
    ("Dance", 20, 19, 0, 7),
];

const FOLDERS: [(u128, &str); 7] = [
    (1, "My clothes"),
    (2, "My body parts"),
    (3, "My accessories"),
    (4, "Furniture"),
    (5, "Pictures"),
    (6, "Papers"),
    (7, "Effects"),
];

const BASE: u128 = 0x5085_0000_0000;

/// The item `style` `thing` (their places in the lists).
pub(crate) fn item(style: usize, thing: usize) -> Uuid {
    Uuid::from_u128(BASE + 0x1000 + (style * THINGS.len() + thing) as u128)
}

fn folder(world: &mut World, id: u128, parent: Uuid, name: &str, kind: i32) -> Uuid {
    let id = Uuid::from_u128(BASE + id);
    let folder = Folder {
        info: InvFolder {
            id,
            parent,
            name: name.into(),
            type_default: kind,
            version: 1,
            ..Default::default()
        },
        children: Vec::new(),
        items: Vec::new(),
        state: FetchState::Fetched,
        library: false,
    };
    world.inventory.folders.insert(id, folder);
    if let Some(parent) = world.inventory.folders.get_mut(&parent) {
        parent.children.push(id);
    }
    id
}

pub(crate) fn seed(world: &mut World, more: usize) {
    let agent = world.agent_id;
    let root = world.inventory.root;
    appearance::seed_demo(&mut world.inventory, agent);
    let new = |id: Uuid, parent: Uuid, name: String, (kind, inv_type, flags): (i32, i32, u32), created_at: i64| InvItem {
        id,
        parent,
        name,
        asset_type: kind,
        inv_type,
        flags,
        asset_id: Uuid::from_u128(id.as_u128() + (1 << 64)),
        creator: agent,
        owner: agent,
        created_at,
        base_mask: 0x7fff_ffff,
        owner_mask: 0x7fff_ffff,
        next_owner_mask: 0x7fff_ffff,
        ..Default::default()
    };
    let mut items = Vec::new();
    for (id, name) in FOLDERS {
        folder(world, id, root, name, -1);
    }
    let mut created = 1_700_000_000;
    for (s, style) in STYLES.into_iter().enumerate() {
        for (t, (thing, kind, inv_type, flags, place)) in THINGS.into_iter().enumerate() {
            created += 60;
            let parent = Uuid::from_u128(BASE + place);
            items.push(new(
                item(s, t),
                parent,
                format!("{style} {thing}"),
                (kind, inv_type, flags),
                created,
            ));
        }
    }
    let landmarks = appearance::system_folder(&world.inventory, 3).unwrap_or_else(|| folder(world, 9, root, "Landmarks", 3));
    for (n, name) in ["Night Harbour", "Beach at Dawn", "Clock Tower"].into_iter().enumerate() {
        let id = Uuid::from_u128(BASE + 0xb000 + n as u128);
        items.push(new(id, landmarks, name.into(), (3, 3, 0), created));
    }
    // (called as the word "Sit on ground" is looked for with)
    let sit = Uuid::from_u128(BASE + 0xc000);
    items.push(new(sit, Uuid::from_u128(BASE + 7), "Sit".into(), (20, 19, 0), created));
    // for the speed: names as people have them, a few hundred to a folder
    const PER_FOLDER: usize = 400;
    for n in 0..more {
        let place = 0x10_0000 + (n / PER_FOLDER) as u128;
        if n % PER_FOLDER == 0 {
            folder(world, place, root, &format!("Box {}", n / PER_FOLDER + 1), -1);
        }
        let (style, (thing, kind, inv_type, flags, _)) = (STYLES[n % STYLES.len()], THINGS[n / STYLES.len() % THINGS.len()]);
        let id = Uuid::from_u128(BASE + 0x100_0000 + n as u128);
        let name = format!("{style} {thing} no. {}", n + 1);
        items.push(new(
            id,
            Uuid::from_u128(BASE + place),
            name,
            (kind, inv_type, flags),
            1_600_000_000 + n as i64,
        ));
    }
    world.inventory.add_items(items);
    // a shirt, a jacket and the body parts on
    let on = Wear::WearItems {
        items: vec![item(0, 1), item(6, 3), item(0, 8), item(0, 9), item(0, 10)],
        replace: false,
        point: 0,
    };
    if let Ok((change, _)) = appearance::plan(&world.inventory, on, &Default::default()) {
        let _ = appearance::demo_mutate(&mut world.inventory, agent, &change);
    }
}

/// The demo's grid answers with its own folders, whatever was put in since:
/// a listing keeps the made-up folders and items that stand in its folder.
pub(crate) fn keep(world: &World, listing: &mut FolderContents) {
    let Some(folder) = world.inventory.folders.get(&listing.folder_id) else {
        return;
    };
    let made_up = |id: &Uuid| (BASE..BASE + (1 << 32)).contains(&id.as_u128());
    for id in folder.children.iter().filter(|id| made_up(id)) {
        if listing.folders.iter().all(|f| f.id != *id) {
            listing.folders.extend(world.inventory.folders.get(id).map(|f| f.info.clone()));
        }
    }
    let listed: std::collections::HashSet<_> = listing.items.iter().map(|it| it.id).collect();
    let kept = folder.items.iter().filter(|id| made_up(id) && !listed.contains(id));
    listing.items.extend(kept.filter_map(|id| world.inventory.items.get(id).cloned()));
}
