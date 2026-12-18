use super::*;
use crate::world::inventory::{FetchState, Folder};
use aurora_net::inventory::InvFolder;
use std::sync::Arc;

fn fixture() -> (World, Uuid, TaskItem) {
    let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    for event in crate::demo::events() {
        world.apply(event);
    }
    let object = world.objects.iter().find(|(_, o)| o.key.local_id == 118).unwrap().1.full_id;
    let item = TaskItem {
        item_id: Uuid::from_u128(99001),
        parent_id: object,
        owner_id: world.agent_id,
        owner_mask: perm::COPY | perm::TRANSFER,
        asset_type: 0,
        ..Default::default()
    };
    (world, object, item)
}

#[test]
fn notecard_description_updates_task_metadata_without_replacing_the_asset_or_permissions() {
    let (world, object, mut item) = fixture();
    item.asset_type = 7;
    item.inv_type = 7;
    item.asset_id = Uuid::from_u128(99002);
    item.name = "Instructions".into();
    item.owner_mask |= perm::MODIFY;
    let idx = world.objects.index_of_uuid(&object).expect("object");
    let mut tool = BuildTool::default();
    tool.contents.objects.entry(object).or_default().items.push(item.clone());
    tool.describe_item(&world, idx, item.item_id, "Updated description");
    assert_eq!(tool.contents.objects[&object].items[0].description, "Updated description");
    assert!(
        matches!(&tool.out[..], [aurora_net::NetCommand::Build(aurora_net::build::BuildCmd::UpdateTaskInventory { item: updated, .. })]
        if updated.item_id == item.item_id && updated.asset_id == item.asset_id
            && updated.name == item.name && updated.owner_mask == item.owner_mask
            && updated.description == "Updated description")
    );
}

#[test]
fn owner_can_copy_without_transfer_and_move_without_copy_but_foreign_items_need_both() {
    let (world, object, mut item) = fixture();
    item.owner_mask = perm::COPY;
    assert_eq!(kind(&world, object, &item, true), Ok(TransferKind::Copy));
    item.owner_mask = 0;
    assert!(matches!(kind(&world, object, &item, true), Ok(TransferKind::Move { .. })));
    assert!(kind(&world, object, &item, false).is_err());
    item.owner_id = Uuid::from_u128(99100);
    item.owner_mask = perm::COPY | perm::TRANSFER;
    assert!(kind(&world, object, &item, false).is_err());
    item.everyone_mask = perm::COPY;
    assert_eq!(kind(&world, object, &item, false), Ok(TransferKind::Copy));
    item.owner_mask = perm::COPY;
    assert!(kind(&world, object, &item, false).is_err());
}

#[test]
fn copy_uses_active_group_and_group_owned_items_still_need_transfer() {
    let (mut world, object, mut item) = fixture();
    world.groups.active = Uuid::from_u128(99101);
    item.group_id = world.groups.active;
    item.group_owned = true;
    item.owner_mask = perm::COPY | perm::TRANSFER;
    assert!(kind(&world, object, &item, false).is_err());
    item.group_mask = perm::COPY;
    assert_eq!(kind(&world, object, &item, false), Ok(TransferKind::Copy));
    world.groups.active = Uuid::nil();
    assert!(kind(&world, object, &item, false).is_err());
    item.everyone_mask = perm::COPY;
    assert_eq!(kind(&world, object, &item, false), Ok(TransferKind::Copy));
    item.owner_mask = 0;
    assert!(kind(&world, object, &item, false).is_err());
}

#[test]
fn no_copy_attachments_and_anonymous_or_mismatched_sources_are_rejected() {
    let (mut world, object, mut item) = fixture();
    let idx = world.objects.index_of_uuid(&object).unwrap();
    let o = world.objects.get_mut(idx).unwrap();
    o.parent_id = 1;
    o.state = 0x10;
    item.owner_mask = 0;
    // The item rule (LLTaskInvFVBridge::startDrag): no reference path takes a no-copy
    // item out of an attachment, owned or not.
    assert_eq!(
        kind(&world, object, &item, true),
        Err(aurora_i18n::tr!("task-transfer-attachment-no-copy"))
    );
    assert_eq!(
        kind(&world, object, &item, false),
        Err(aurora_i18n::tr!("task-transfer-attachment-no-copy"))
    );
    item.owner_mask = perm::COPY;
    assert_eq!(kind(&world, object, &item, true), Ok(TransferKind::Copy));
    assert!(kind(&world, Uuid::from_u128(99102), &item, true).is_err());
    item.parent_id = Uuid::nil();
    assert!(kind(&world, object, &item, true).is_err());
    item.parent_id = object;
    item.is_folder = true;
    assert!(kind(&world, object, &item, true).is_err());
}

#[test]
fn rlva_locked_attachment_refuses_a_no_copy_move() {
    use aurora_net::{ChatMessage, ChatSourceType, ChatType};
    let (mut world, _, _) = fixture();
    let worn = Uuid::from_u128(99050);
    world.inventory.items.insert(
        worn,
        aurora_net::inventory::InvItem {
            id: worn,
            asset_type: 6,
            flags: 1,
            ..Default::default()
        },
    );
    let region = world.main_region.expect("demo region");
    world.objects.upsert(
        region,
        crate::demo::outfit_attachment(&aurora_net::AttachRequest {
            item_id: worn,
            owner_id: Uuid::nil(),
            point: 1,
            add: true,
            flags: 1,
            group_mask: 0,
            everyone_mask: 0,
            next_owner_mask: 0,
            name: String::new(),
            desc: String::new(),
        }),
    );
    world.rlva.configure(true);
    assert!(world.rlva.receive(&ChatMessage {
        from_name: "RLVa test object".into(),
        source_id: Uuid::from_u128(1),
        owner_id: world.agent_id,
        source_type: ChatSourceType::Object,
        chat_type: ChatType::OwnerSay,
        region: None,
        position: glam::Vec3::ZERO,
        message: "@remattach:chest=n".into(),
    }));
    let idx = world.objects.index_of_uuid(&worn).expect("worn attachment");
    assert!(world.rlva_contents_locked(idx));
    let item = TaskItem {
        item_id: Uuid::from_u128(99051),
        parent_id: worn,
        owner_id: world.agent_id,
        owner_mask: 0,
        name: "Cube".into(),
        ..Default::default()
    };
    // decided before either rule: a locked attachment keeps all its contents
    for rule in [Rule::Item, Rule::Contents] {
        assert_eq!(kind_under(&world, worn, &item, true, rule), Err(aurora_i18n::tr!("rlva-blocked")));
    }
}

#[test]
fn script_presence_strengthens_confirmation_and_preferences_keep_separate_choices() {
    let (world, object, mut item) = fixture();
    item.owner_mask = 0;
    let mut tool = BuildTool::default();
    tool.props.insert(
        object,
        ObjectProps {
            owner_id: world.agent_id,
            ..Default::default()
        },
    );
    assert_eq!(
        tool.task_transfer_kind(&world, object, &item),
        Ok(TransferKind::Move { scripted: false })
    );
    tool.contents.objects.entry(object).or_default().items.push(TaskItem {
        asset_type: 10,
        ..Default::default()
    });
    assert_eq!(
        tool.task_transfer_kind(&world, object, &item),
        Ok(TransferKind::Move { scripted: true })
    );
    assert!(!approved(None, false));
    assert!(approved(Some(false), false));
    assert!(!approved(Some(false), true));
    assert!(approved(Some(true), true));
    assert!(approved(Some(true), false));
    let mut prefs: crate::ui::inventory::InventoryPreferences = serde_json::from_str("{}").unwrap();
    assert!(prefs.warn_task_move && prefs.warn_scripted_task_move);
    prefs.warn_task_move = false;
    let prefs: crate::ui::inventory::InventoryPreferences = serde_json::from_str(&serde_json::to_string(&prefs).unwrap()).unwrap();
    assert!(!prefs.warn_task_move && prefs.warn_scripted_task_move);
}

fn folder(inv: &mut Inventory, n: u128, parent: Uuid, kind: i32, library: bool) -> Uuid {
    let id = Uuid::from_u128(n);
    inv.folders.insert(
        id,
        Folder {
            info: InvFolder {
                id,
                parent,
                type_default: kind,
                ..Default::default()
            },
            children: Vec::new(),
            items: Vec::new(),
            state: FetchState::Fetched,
            library,
        },
    );
    id
}

#[test]
fn destinations_accept_regular_and_trash_folders_and_reject_protected_library_outfit_and_cycles() {
    let (_, _, mut item) = fixture();
    let mut inv = Inventory {
        root: Uuid::from_u128(1),
        ..Default::default()
    };
    folder(&mut inv, 1, Uuid::nil(), 8, false);
    let root = inv.root;
    assert!(destination(&inv, root, &item));
    for (n, kind) in [(2, -1), (3, 14), (4, 3)] {
        let id = folder(&mut inv, n, root, kind, false);
        assert!(destination(&inv, id, &item));
    }
    for (n, kind) in [(10, 46), (11, 47), (12, 48), (13, 50), (14, 53), (15, 54)] {
        let id = folder(&mut inv, n, root, kind, false);
        let child = folder(&mut inv, n + 100, id, -1, false);
        assert!(!destination(&inv, child, &item));
    }
    let lib = folder(&mut inv, 20, root, -1, true);
    assert!(!destination(&inv, lib, &item));
    let cyclic = folder(&mut inv, 21, Uuid::from_u128(21), -1, false);
    assert!(!destination(&inv, cyclic, &item));
    let fav = folder(&mut inv, 22, root, 23, false);
    assert!(!destination(&inv, fav, &item));
    item.asset_type = 3;
    assert!(destination(&inv, fav, &item));
    item.asset_type = 24;
    item.inv_type = 3;
    assert!(destination(&inv, fav, &item));
    item.inv_type = 0;
    assert!(!destination(&inv, fav, &item));
}

#[test]
fn contents_menu_queues_the_same_reviewable_request_without_sending_a_transfer() {
    let (world, object, item) = fixture();
    let idx = world.objects.index_of_uuid(&object).unwrap();
    let mut tool = BuildTool::default();
    tool.copy_contents_to_inventory(&world, idx, std::slice::from_ref(&item));
    assert!(tool.out.is_empty());
    assert!(
        matches!(&tool.ui.requests[..], [super::super::ui::Request::CopyContents { object: source, items }]
        if *source == object && items == &[item])
    );
}

#[test]
fn demo_delivery_copies_a_copyable_item_and_removes_only_the_no_copy_original() {
    use aurora_net::{NetEvent, build::BuildCmd};
    let (mut world, object, _) = fixture();
    let key = world.objects.get(world.objects.index_of_uuid(&object).unwrap()).unwrap().key;
    let mut sim = super::super::demo_sim::DemoSim::default();
    let list = sim.reply(
        &world,
        &BuildCmd::RequestTaskInventory {
            handle: key.region,
            local_id: key.local_id,
            object_id: object,
        },
    );
    let items = list
        .iter()
        .find_map(|e| match e {
            NetEvent::TaskInventory { result: Ok(items), .. } => Some(items.clone()),
            _ => None,
        })
        .unwrap();
    for copy in [true, false] {
        let task = items
            .iter()
            .find(|i| !i.is_folder && (i.owner_mask & perm::COPY != 0) == copy)
            .unwrap();
        let events = sim.reply(
            &world,
            &BuildCmd::MoveTaskInventory {
                handle: key.region,
                local_id: key.local_id,
                item_id: task.item_id,
                folder_id: world.inventory.root,
            },
        );
        for event in events {
            world.apply(event);
        }
        assert!(
            world
                .inventory
                .items
                .values()
                .any(|i| i.name == task.name && i.asset_type == task.asset_type as i32)
        );
        let list = sim.reply(
            &world,
            &BuildCmd::RequestTaskInventory {
                handle: key.region,
                local_id: key.local_id,
                object_id: object,
            },
        );
        let current = list
            .iter()
            .find_map(|e| match e {
                NetEvent::TaskInventory { result: Ok(items), .. } => Some(items),
                _ => None,
            })
            .unwrap();
        assert_eq!(current.iter().any(|i| i.item_id == task.item_id), copy);
    }
}

#[test]
fn contents_copy_copies_moves_or_refuses_the_whole_object() {
    let (world, object, item) = fixture();
    let card = TaskItem {
        item_id: Uuid::from_u128(99010),
        name: "Card".into(),
        ..item.clone()
    };
    let cube = TaskItem {
        item_id: Uuid::from_u128(99011),
        name: "Cube".into(),
        owner_id: Uuid::from_u128(99012),
        owner_mask: perm::TRANSFER,
        ..item.clone()
    };
    let script = TaskItem {
        item_id: Uuid::from_u128(99013),
        asset_type: 10,
        inv_type: 10,
        ..item.clone()
    };
    let all = contents_transfer(&world, object, &[card.clone(), script.clone()], false, Rule::Contents).expect("copyable");
    assert!(all.moved.is_empty());
    assert!(all.scripted);
    // move_inv_category_world_to_agent: a no-copy item moves out of our own object
    let ours = contents_transfer(&world, object, &[card.clone(), cube.clone()], true, Rule::Contents).expect("ours");
    assert_eq!(ours.moved, vec![cube.item_id]);
    assert!(!ours.scripted);
    // ...and refuses the whole copy from someone else's
    let refused = contents_transfer(&world, object, &[card.clone(), cube], false, Rule::Contents).expect_err("refused");
    assert!(refused.contains("Cube"), "{refused}");
    let folder = TaskItem { is_folder: true, ..card };
    assert_eq!(
        contents_transfer(&world, object, &[folder], true, Rule::Contents),
        Err(aurora_i18n::tr!("contents-copy-nothing").to_owned())
    );
}

#[test]
fn an_owned_worn_object_gives_up_its_no_copy_contents_but_not_one_item_at_a_time() {
    // move_inv_category_world_to_agent (whole contents) has no attachment test and asks
    // permYouOwner(); LLTaskInvFVBridge::startDrag (one item, a selection) refuses a no-copy
    // item of any attachment. A Library item cannot be in an object's contents.
    let (mut world, object, item) = fixture();
    let agent = world.agent_id;
    let group = Uuid::from_u128(99103);
    world.groups.active = group;
    let idx = world.objects.index_of_uuid(&object).unwrap();
    let o = world.objects.get_mut(idx).unwrap();
    o.parent_id = 1;
    o.state = 0x10;
    let scripted = o.update_flags & (1 << 6) != 0;
    let refused = Err(aurora_i18n::tr!("task-transfer-attachment-no-copy"));
    let moves = Ok(TransferKind::Move { scripted });
    let someone = Uuid::from_u128(99104);
    let cases = [
        (
            "the owner's no-copy item",
            TaskItem {
                owner_mask: perm::TRANSFER | perm::MODIFY,
                ..item.clone()
            },
            moves,
            refused,
        ),
        (
            "a group-owned no-copy item",
            TaskItem {
                owner_id: group,
                group_id: group,
                group_owned: true,
                owner_mask: perm::TRANSFER,
                group_mask: perm::MODIFY,
                ..item.clone()
            },
            moves,
            refused,
        ),
        (
            "someone else's no-copy item inside our attachment",
            TaskItem {
                owner_id: someone,
                owner_mask: perm::TRANSFER,
                ..item.clone()
            },
            moves,
            refused,
        ),
        (
            "no copy, no transfer, no modify",
            TaskItem {
                owner_mask: 0,
                ..item.clone()
            },
            moves,
            refused,
        ),
        (
            "someone else's copy without transfer (the object is ours, so it moves under both rules)",
            TaskItem {
                owner_id: someone,
                owner_mask: 0,
                everyone_mask: perm::COPY,
                ..item.clone()
            },
            moves,
            moves,
        ),
        (
            "the owner's copy without transfer",
            TaskItem {
                owner_mask: perm::COPY | perm::MODIFY,
                ..item.clone()
            },
            Ok(TransferKind::Copy),
            Ok(TransferKind::Copy),
        ),
        (
            "copy and transfer, no modify",
            TaskItem {
                owner_mask: perm::COPY | perm::TRANSFER,
                ..item.clone()
            },
            Ok(TransferKind::Copy),
            Ok(TransferKind::Copy),
        ),
        (
            "full permissions",
            TaskItem {
                owner_mask: perm::COPY | perm::TRANSFER | perm::MODIFY,
                ..item.clone()
            },
            Ok(TransferKind::Copy),
            Ok(TransferKind::Copy),
        ),
    ];
    for (label, task, contents, single) in cases {
        assert_eq!(
            kind_under(&world, object, &task, true, Rule::Contents),
            contents,
            "{label}: whole contents"
        );
        assert_eq!(kind_under(&world, object, &task, true, Rule::Item), single, "{label}: one item");
        assert_eq!(kind(&world, object, &task, true), single, "{label}: kind() is the item rule");
    }
    // someone else's attachment: neither rule gives up a no-copy item
    let no_copy = TaskItem {
        owner_mask: 0,
        owner_id: agent,
        ..item
    };
    for rule in [Rule::Item, Rule::Contents] {
        assert_eq!(
            kind_under(&world, object, &no_copy, false, rule),
            refused,
            "not our attachment, {rule:?}"
        );
    }
}

#[test]
fn a_drop_checks_the_item_under_the_rule_its_drag_started_with() {
    let (mut world, object, item) = fixture();
    let idx = world.objects.index_of_uuid(&object).unwrap();
    let o = world.objects.get_mut(idx).unwrap();
    o.parent_id = 1;
    o.state = 0x10;
    let scripted = o.update_flags & (1 << 6) != 0;
    let item = TaskItem { owner_mask: 0, ..item };
    let mut tool = BuildTool::default();
    tool.props.insert(
        object,
        ObjectProps {
            owner_id: world.agent_id,
            ..Default::default()
        },
    );
    // the drag of the root Contents folder: its drop moves the item
    assert_eq!(
        tool.task_transfer_kind_under(&world, object, &item, Rule::Contents),
        Ok(TransferKind::Move { scripted })
    );
    // a row or a selection: its drop refuses it, as does the plain item check
    let refused = Err(aurora_i18n::tr!("task-transfer-attachment-no-copy"));
    assert_eq!(tool.task_transfer_kind_under(&world, object, &item, Rule::Item), refused);
    assert_eq!(tool.task_transfer_kind(&world, object, &item), refused);
}

#[test]
fn contents_folder_name_drops_what_an_inventory_name_cannot_hold() {
    assert_eq!(
        contents_folder_name(
            "  Boutique | Gift
 box "
        ),
        "Boutique  Gift box"
    );
    assert_eq!(contents_folder_name(" 	"), crate::text_validation::default_name("common-object"));
    assert_eq!(contents_folder_name(&"x".repeat(80)).chars().count(), 63);
}
