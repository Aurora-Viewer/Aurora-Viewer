use super::*;
use crate::scene::avatar::AvatarLibrary;
use crate::world::notifications::Response;
use aurora_net::inventory::InvFolder;
use std::sync::Arc;

const MERCHANT: Uuid = Uuid::from_u128(0xabcdef);
const STRANGER: Uuid = Uuid::from_u128(0xfedcba);
const PURCHASES: Uuid = Uuid::from_u128(0x5000);

fn world() -> World {
    let mut world = World::new(Arc::new(AvatarLibrary::load()));
    world.agent_id = Uuid::from_u128(1);
    world.inventory.root = Uuid::from_u128(90_000);
    world.inventory.created_folders(vec![InvFolder {
        id: world.inventory.root,
        name: "Inventory".into(),
        type_default: 8,
        ..Default::default()
    }]);
    crate::world::inventory::demo::seed(&mut world.inventory, world.agent_id);
    world.inventory.created_folders(vec![InvFolder {
        id: PURCHASES,
        parent: world.inventory.root,
        name: "Purchases".into(),
        type_default: -1,
        ..Default::default()
    }]);
    world.purchases.folder = PURCHASES;
    world
}

fn object_offer(owner: Uuid, kind: u8) -> InstantMessage {
    InstantMessage {
        from_agent_id: owner,
        from_name: "Vendor".into(),
        to_agent_id: Uuid::from_u128(1),
        dialog: im::TASK_INVENTORY_OFFERED,
        session_id: Uuid::from_u128(42),
        message: "Box".into(),
        offline: false,
        from_group: false,
        binary_bucket: vec![kind],
        timestamp: 0,
    }
}

/// Delivers `offer`, answers it, and returns the folder the accept names
/// (None when nothing was accepted).
fn answer(world: &mut World, offer: InstantMessage, response: Response) -> Option<Uuid> {
    world.apply(aurora_net::NetEvent::InstantMessage(offer));
    let id = world.notifications.list.last().expect("offer notification").id;
    let (commands, _) = world.respond_notification(id, response);
    commands.iter().find_map(|c| match c {
        NetCommand::SendImDialog {
            dialog: im::TASK_INVENTORY_ACCEPTED,
            bucket,
            ..
        } => Uuid::from_slice(bucket).ok(),
        _ => None,
    })
}

fn objects(world: &World) -> Uuid {
    actions::system(&world.inventory, 6).unwrap_or(world.inventory.root)
}

#[test]
fn purchase_folder_defaults_to_none_and_persists() {
    let old: crate::ui::inventory::InventoryPreferences = serde_json::from_str("{}").unwrap();
    assert!(old.purchase_folder.is_nil());
    let mut prefs = old;
    prefs.purchase_folder = PURCHASES;
    let saved: crate::ui::inventory::InventoryPreferences = serde_json::from_str(&serde_json::to_string(&prefs).unwrap()).unwrap();
    assert_eq!(saved.purchase_folder, PURCHASES);
}

#[test]
fn a_paid_vendor_delivery_goes_to_the_purchase_folder() {
    for kind in [6u8, 8, 7, 13] {
        let mut w = world();
        w.purchases.paid(MERCHANT, w.agent_id, Instant::now());
        assert_eq!(
            answer(&mut w, object_offer(MERCHANT, kind), Response::Accept),
            Some(PURCHASES),
            "kind {kind}"
        );
    }
}

#[test]
fn offers_from_objects_not_paid_keep_their_folder() {
    let mut w = world();
    w.purchases.paid(MERCHANT, w.agent_id, Instant::now());
    let expected = objects(&w);
    assert_eq!(answer(&mut w, object_offer(STRANGER, 6), Response::Accept), Some(expected));
}

#[test]
fn each_vendor_paid_keeps_its_own_window() {
    let mut w = world();
    let now = Instant::now();
    w.purchases.paid(MERCHANT, w.agent_id, now);
    w.purchases.paid(STRANGER, w.agent_id, now);
    assert_eq!(answer(&mut w, object_offer(MERCHANT, 6), Response::Accept), Some(PURCHASES));
    assert_eq!(answer(&mut w, object_offer(STRANGER, 6), Response::Accept), Some(PURCHASES));
}

#[test]
fn a_payment_counts_for_a_while_only() {
    let mut w = world();
    let Some(long_ago) = Instant::now().checked_sub(WINDOW + Duration::from_secs(1)) else {
        return;
    };
    w.purchases.paid(MERCHANT, w.agent_id, long_ago);
    let expected = objects(&w);
    assert_eq!(answer(&mut w, object_offer(MERCHANT, 6), Response::Accept), Some(expected));
}

#[test]
fn paying_ones_own_object_is_not_a_purchase() {
    let mut w = world();
    let me = w.agent_id;
    w.purchases.paid(me, me, Instant::now());
    let expected = objects(&w);
    assert_eq!(answer(&mut w, object_offer(me, 6), Response::Accept), Some(expected));
}

#[test]
fn no_folder_or_a_folder_gone_keeps_the_legacy_folder() {
    let mut w = world();
    w.purchases.folder = Uuid::nil();
    w.purchases.paid(MERCHANT, w.agent_id, Instant::now());
    let expected = objects(&w);
    assert_eq!(answer(&mut w, object_offer(MERCHANT, 6), Response::Accept), Some(expected));

    let mut w = world();
    let trash = actions::system(&w.inventory, 14).expect("trash");
    w.inventory.folders.get_mut(&PURCHASES).expect("folder").info.parent = trash;
    assert!(w.purchase_folder(objects(&w)).is_none(), "a folder in the Trash takes nothing");
    w.purchases.paid(MERCHANT, w.agent_id, Instant::now());
    let expected = objects(&w);
    assert_eq!(answer(&mut w, object_offer(MERCHANT, 6), Response::Accept), Some(expected));
}

#[test]
fn a_declined_purchase_is_not_accepted_anywhere() {
    let mut w = world();
    w.purchases.paid(MERCHANT, w.agent_id, Instant::now());
    assert_eq!(answer(&mut w, object_offer(MERCHANT, 6), Response::Decline), None);
    assert!(w.purchases.offers.is_empty());
}

#[test]
fn a_purchase_wins_over_received_items_filing() {
    let mut w = world();
    w.received_items.enabled = true;
    w.purchases.paid(MERCHANT, w.agent_id, Instant::now());
    // answered at once, not held for a sender folder
    assert_eq!(answer(&mut w, object_offer(MERCHANT, 6), Response::Accept), Some(PURCHASES));
    // an offer from someone else is still filed by sender (held)
    assert_eq!(answer(&mut w, object_offer(STRANGER, 6), Response::Accept), None);
}

#[test]
fn a_buy_names_the_purchase_folder_when_it_is_valid() {
    let mut w = world();
    let mut buy = NetCommand::BuyObject {
        handle: 1,
        local_id: 2,
        folder: objects(&w),
        sale_type: 2,
        price: 10,
        group_id: Uuid::nil(),
    };
    w.route_purchase(&mut buy);
    assert!(matches!(buy, NetCommand::BuyObject { folder, .. } if folder == PURCHASES));

    w.purchases.folder = Uuid::from_u128(0x777);
    let mut buy = NetCommand::BuyObject {
        handle: 1,
        local_id: 2,
        folder: w.inventory.root,
        sale_type: 3,
        price: 10,
        group_id: Uuid::nil(),
    };
    w.route_purchase(&mut buy);
    assert!(
        matches!(buy, NetCommand::BuyObject { folder, .. } if folder == w.inventory.root),
        "an unknown folder changes nothing"
    );
}

#[test]
fn marketplace_listings_never_hold_purchases() {
    let mut w = world();
    let listings = actions::system(&w.inventory, 53).expect("Marketplace Listings");
    w.inventory.folders.get_mut(&PURCHASES).expect("folder").info.parent = listings;
    assert!(!holds(&w.inventory, listings));
    assert!(!holds(&w.inventory, PURCHASES), "nor a listing inside it");
    w.purchases.paid(MERCHANT, w.agent_id, Instant::now());
    let expected = objects(&w);
    assert_eq!(answer(&mut w, object_offer(MERCHANT, 6), Response::Accept), Some(expected));
}

#[test]
fn only_folders_the_user_made_hold_purchases() {
    let mut w = world();
    let add = |w: &mut World, id: u128, parent: Uuid, name: &str| {
        w.inventory.created_folders(vec![InvFolder {
            id: Uuid::from_u128(id),
            parent,
            name: name.into(),
            type_default: -1,
            ..Default::default()
        }]);
        Uuid::from_u128(id)
    };
    let root = w.inventory.root;
    assert!(holds(&w.inventory, PURCHASES));
    let nested = add(&mut w, 0x5001, PURCHASES, "Events");
    assert!(holds(&w.inventory, nested), "a folder in a folder of the user's");
    assert!(!holds(&w.inventory, root), "the inventory root");
    w.inventory.created_folders(vec![InvFolder {
        id: Uuid::from_u128(0x5006),
        parent: root,
        name: "Objects".into(),
        type_default: 6,
        ..Default::default()
    }]);
    let objects = actions::system(&w.inventory, 6).expect("Objects");
    assert!(!holds(&w.inventory, objects), "Objects itself is a system folder");
    let sorted = add(&mut w, 0x5002, objects, "Furniture");
    let deeper = add(&mut w, 0x5003, sorted, "Chairs");
    assert!(
        holds(&w.inventory, sorted) && holds(&w.inventory, deeper),
        "the user's folders inside Objects"
    );
    for kind in [14, 46, 48, 50, 53] {
        let Some(system) = actions::system(&w.inventory, kind) else {
            continue;
        };
        assert!(!holds(&w.inventory, system), "system folder {kind}");
        let inside = add(&mut w, 0x5100 + kind as u128, system, "Mine");
        assert!(!holds(&w.inventory, inside), "a folder inside system folder {kind}");
    }
    for (n, name) in ["#Aurora", "#firestorm", "#RLV"].into_iter().enumerate() {
        let top = add(&mut w, 0x5200 + n as u128, root, name);
        let inside = add(&mut w, 0x5300 + n as u128, top, "Mine");
        assert!(!holds(&w.inventory, top), "{name}");
        assert!(!holds(&w.inventory, inside), "inside {name}");
    }
    let lookalike = add(&mut w, 0x5400, PURCHASES, "#Aurora");
    assert!(holds(&w.inventory, lookalike), "only the root's #Aurora is reserved");
}

/// Show in inventory (ShowInInventory) finds a kept purchase in the purchase
/// folder, each delivery being a new item, as on the grid.
#[test]
fn show_in_inventory_finds_a_purchase_in_its_folder() {
    let mut w = world();
    w.inventory_offers.show_accepted = true;
    for n in 0..2u128 {
        w.purchases.paid(MERCHANT, w.agent_id, Instant::now());
        assert_eq!(answer(&mut w, object_offer(MERCHANT, 6), Response::Accept), Some(PURCHASES));
        let box_id = Uuid::from_u128(0x6000 + n);
        w.apply(aurora_net::NetEvent::InventoryUpdated {
            bulk: false,
            folders: Vec::new(),
            items: vec![aurora_net::inventory::InvItem {
                id: box_id,
                parent: PURCHASES,
                name: "Box".into(),
                asset_type: 6,
                inv_type: 6,
                owner: w.agent_id,
                ..Default::default()
            }],
        });
        assert_eq!(w.take_inventory_reveal(Instant::now()), Some(box_id), "delivery {n}");
    }
}

#[test]
fn pending_offers_past_the_limit_let_only_the_oldest_go() {
    let mut p = Purchases {
        folder: PURCHASES,
        ..Default::default()
    };
    let now = Instant::now();
    p.paid(MERCHANT, Uuid::from_u128(1), now);
    let offer = object_offer(MERCHANT, 6);
    for id in 0..=LIMIT as u64 {
        p.offer(&offer, id, now);
    }
    assert_eq!(p.offers.len(), LIMIT);
    assert!(!p.offers.contains(&0), "the oldest is let go");
    assert!(
        p.offers.contains(&1) && p.offers.contains(&(LIMIT as u64)),
        "the newer keep their routing"
    );
}

#[test]
fn an_offer_given_back_its_filing_keeps_its_arrival_order() {
    let mut p = Purchases {
        folder: PURCHASES,
        ..Default::default()
    };
    // a shared gift (id 5) waited under RLVa while newer purchases came
    for id in (1..5).chain(6..=8) {
        p.keep(id);
    }
    p.keep(5);
    assert_eq!(p.offers.iter().copied().collect::<Vec<_>>(), [1, 2, 3, 4, 5, 6, 7, 8]);
    // kept once only
    p.keep(5);
    assert_eq!(p.offers.len(), 8);
    // full: an older one given back is the oldest, so it is the one let go
    let mut p = Purchases {
        folder: PURCHASES,
        ..Default::default()
    };
    for id in 10..10 + LIMIT as u64 {
        p.keep(id);
    }
    p.keep(3);
    assert_eq!(p.offers.len(), LIMIT);
    assert!(!p.offers.contains(&3) && p.offers.contains(&10), "the newer keep their routing");
    // full, one given back between them: it takes its place, the oldest goes
    let mut p = Purchases {
        folder: PURCHASES,
        ..Default::default()
    };
    for id in (10..=10 + LIMIT as u64).filter(|id| *id != 40) {
        p.keep(id);
    }
    p.keep(40);
    assert_eq!(p.offers.len(), LIMIT);
    assert!(!p.offers.contains(&10) && p.offers.contains(&40));
    assert!(p.offers.iter().zip(p.offers.iter().skip(1)).all(|(a, b)| a < b), "oldest first");
}
