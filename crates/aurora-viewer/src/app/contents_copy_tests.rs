use super::*;
use crate::world::inventory::{FetchState, Folder, Inventory};
use aurora_net::build::TaskItem;
use aurora_net::inventory::{InvFolder, InvItem};

#[test]
fn folder_copies_refresh_permissions_and_refuse_missing_items_and_no_copy_worn_contents() {
    use crate::build::{BuildTool, task_inventory};
    use aurora_net::build::perm;
    let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    for event in crate::demo::events() {
        world.apply(event);
    }
    let idx = world.objects.index_of_uuid(&crate::demo::action_id(118)).unwrap();
    let agent = world.agent_id;
    let object = world.objects.get_mut(idx).unwrap();
    object.owner_id = agent;
    let object = object.full_id;
    let item = TaskItem {
        item_id: Uuid::from_u128(99001),
        parent_id: object,
        owner_id: agent,
        name: "Outfit".into(),
        asset_type: 5,
        inv_type: 18,
        owner_mask: perm::COPY | perm::TRANSFER,
        ..Default::default()
    };
    let mut build = BuildTool::default();
    build.on_task_inventory(&world, object, Some(1), vec![item.clone()]);
    let request = CopyRequest {
        object,
        name: "Packed outfit".into(),
        items: vec![item.clone()],
        transfer: task_inventory::contents_transfer(&world, object, std::slice::from_ref(&item), true).unwrap(),
        wear: None,
    };
    assert!(refresh_copy(request.clone(), &build, &world).unwrap().transfer.moved.is_empty());
    let mut current = item;
    current.owner_mask &= !perm::COPY;
    let script = TaskItem {
        item_id: Uuid::from_u128(99002),
        asset_type: 10,
        ..current.clone()
    };
    build.on_task_inventory(&world, object, Some(2), vec![current.clone(), script]);
    let updated = refresh_copy(request.clone(), &build, &world).unwrap();
    assert_eq!(updated.items, [current]);
    assert_eq!(updated.name, request.name);
    assert_eq!(updated.transfer.moved, [Uuid::from_u128(99001)]);
    assert!(updated.transfer.scripted, "an unselected script requires the stronger move warning");
    assert!(
        !copy_approval_covers(&request.transfer, &updated.transfer),
        "a copy cannot turn into an unapproved move"
    );
    let object = world.objects.get_mut(idx).unwrap();
    object.parent_id = 1;
    object.state = 0x10;
    assert!(refresh_copy(request.clone(), &build, &world).is_err());
    world.objects.get_mut(idx).unwrap().parent_id = 0;
    build.on_task_inventory(&world, request.object, Some(3), Vec::new());
    assert!(
        refresh_copy(request, &build, &world).is_err(),
        "a removed item must never be copied from its stale row"
    );
}

#[test]
fn folder_copy_approval_never_covers_a_new_move_or_a_stronger_script_warning() {
    use crate::build::task_inventory::ContentsTransfer;
    let before = ContentsTransfer {
        moved: vec![Uuid::from_u128(1)],
        scripted: false,
    };
    assert!(copy_approval_covers(&before, &before));
    assert!(copy_approval_covers(
        &before,
        &ContentsTransfer {
            moved: Vec::new(),
            scripted: true
        }
    ));
    assert!(!copy_approval_covers(
        &before,
        &ContentsTransfer {
            moved: before.moved.clone(),
            scripted: true
        }
    ));
    assert!(!copy_approval_covers(
        &before,
        &ContentsTransfer {
            moved: vec![Uuid::from_u128(2)],
            scripted: false
        }
    ));
}

fn record_dispatched(copy: &mut PendingCopy, batch: &CopyRequest, now: Instant) {
    copy.record_batch(batch, now);
    for _ in &batch.items {
        assert!(copy.progress.dispatch(|| {}));
    }
}

fn fixture(wear: bool) -> (PendingCopy, Inventory, Instant) {
    let now = Instant::now();
    let folder = Uuid::from_u128(100);
    let request = CopyRequest {
        object: Uuid::from_u128(101),
        name: "Box".into(),
        items: vec![
            TaskItem {
                name: "Instructions".into(),
                asset_type: 7,
                inv_type: 7,
                ..Default::default()
            },
            TaskItem {
                name: "Instructions".into(),
                asset_type: 7,
                inv_type: 7,
                ..Default::default()
            },
            TaskItem {
                name: "Outfit".into(),
                asset_type: 5,
                inv_type: 18,
                ..Default::default()
            },
        ],
        transfer: crate::build::task_inventory::ContentsTransfer {
            moved: Vec::new(),
            scripted: false,
        },
        wear: wear.then_some(WearMode::Append),
    };
    let mut copy = PendingCopy::new(Uuid::from_u128(102), folder, &request, now, None);
    copy.activate(now);
    let batch = copy.batch().unwrap();
    record_dispatched(&mut copy, &batch, now);
    let mut inv = Inventory::default();
    inv.folders.insert(
        folder,
        Folder {
            info: InvFolder {
                id: folder,
                ..Default::default()
            },
            children: Vec::new(),
            items: Vec::new(),
            state: FetchState::Fetched,
            library: false,
        },
    );
    (copy, inv, now)
}

fn receive(inv: &mut Inventory, folder: Uuid, id: u128, name: &str, asset_type: i32, inv_type: i32) {
    inv.add_items(vec![InvItem {
        id: Uuid::from_u128(id),
        parent: folder,
        name: name.into(),
        asset_type,
        inv_type,
        ..Default::default()
    }]);
}

#[test]
fn contents_copy_waits_for_actual_records_and_matches_types_and_duplicate_names() {
    for wear in [false, true] {
        let (mut copy, mut inv, now) = fixture(wear);
        let folder = copy.folder;
        assert_eq!(copy.poll(&inv, now), CopyState::Pending);
        receive(&mut inv, folder, 201, "Instructions", 7, 7);
        receive(&mut inv, folder, 202, "Outfit", 5, 18);
        receive(&mut inv, folder, 203, "Unrelated", 7, 7);
        receive(&mut inv, folder, 204, "Instructions", 10, 10);
        // A duplicated row/UUID is not a second received copy.
        inv.folders.get_mut(&folder).unwrap().items.push(Uuid::from_u128(201));
        assert_eq!(copy.poll(&inv, now), CopyState::Pending);
        assert_eq!(copy.matched, 2);
        receive(&mut inv, folder, 205, "Instructions", 7, 7);
        assert_eq!(copy.poll(&inv, now), CopyState::Complete);
        assert_eq!(copy.matched, 3);
        assert_eq!(copy.wear.is_some(), wear);
    }
}

#[test]
fn contents_copy_never_confirms_unloaded_missing_or_failed_folders_and_times_out_once() {
    let (mut copy, mut inv, now) = fixture(false);
    let folder = copy.folder;
    receive(&mut inv, folder, 201, "Instructions", 7, 7);
    inv.folders
        .get_mut(&folder)
        .unwrap()
        .items
        .extend([Uuid::from_u128(202), Uuid::from_u128(203)]);
    inv.generation += 1;
    assert_eq!(copy.poll(&inv, now), CopyState::Pending);
    assert_eq!(copy.poll(&inv, now + COPY_TIMEOUT - Duration::from_millis(1)), CopyState::Pending);
    let mut copies = ContentsCopies::default();
    copies.copies.push(copy.clone());
    let outcomes = copies.poll(&inv, now + COPY_TIMEOUT);
    assert_eq!(outcomes.len(), 1);
    assert_eq!(outcomes[0].1, CopyState::Timeout);
    assert_eq!(outcomes[0].0.matched, 1);
    assert!(copies.poll(&inv, now + COPY_TIMEOUT).is_empty());
    inv.folders.get_mut(&folder).unwrap().state = FetchState::Fetching;
    assert_eq!(copy.poll(&inv, now), CopyState::Pending);
    inv.failed(&[folder]);
    assert_eq!(copy.poll(&inv, now), CopyState::Pending);
    inv.folders.remove(&folder);
    assert_eq!(copy.poll(&inv, now), CopyState::Unavailable);
}

#[test]
fn contents_copy_completion_is_emitted_once_and_keeps_independent_requests_separate() {
    let (first, mut inv, now) = fixture(false);
    let folder = first.folder;
    let mut second = PendingCopy::new(Uuid::from_u128(103), Uuid::from_u128(104), &first.source, now, None);
    second.activate(now);
    let batch = second.batch().unwrap();
    record_dispatched(&mut second, &batch, now);
    inv.folders.insert(
        second.folder,
        Folder {
            info: InvFolder {
                id: second.folder,
                ..Default::default()
            },
            items: Vec::new(),
            children: Vec::new(),
            state: FetchState::Fetched,
            library: false,
        },
    );
    let mut copies = ContentsCopies {
        copies: vec![first, second],
        ..Default::default()
    };
    receive(&mut inv, folder, 201, "Instructions", 7, 7);
    receive(&mut inv, folder, 202, "Instructions", 7, 7);
    receive(&mut inv, folder, 203, "Outfit", 5, 18);
    let outcomes = copies.poll(&inv, now);
    assert_eq!(outcomes.len(), 1);
    assert_eq!(outcomes[0].0.request, Uuid::from_u128(102));
    assert_eq!(outcomes[0].1, CopyState::Complete);
    assert_eq!(copies.copies.len(), 1);
    assert!(copies.poll(&inv, now).is_empty());
}

#[test]
fn an_unanswered_folder_creation_reports_timeout_once_and_retains_ownership_of_a_late_reply() {
    let now = Instant::now();
    let id = Uuid::from_u128(301);
    let mut copies = ContentsCopies::default();
    copies.folders.insert(
        id,
        FolderCreation {
            request: CopyRequest {
                object: Uuid::from_u128(302),
                name: "Box".into(),
                items: Vec::new(),
                transfer: crate::build::task_inventory::ContentsTransfer {
                    moved: Vec::new(),
                    scripted: false,
                },
                wear: None,
            },
            folder: Uuid::from_u128(303),
            since: now,
            timed_out: false,
            main_region: None,
            region_changed: false,
        },
    );
    assert!(copies.expired_folders(now + COPY_TIMEOUT - Duration::from_millis(1)).is_empty());
    assert_eq!(copies.expired_folders(now + COPY_TIMEOUT), [(id, "Box".into())]);
    assert!(copies.expired_folders(now + COPY_TIMEOUT).is_empty());
    assert!(copies.owns(id));
    assert!(
        copies.folders.remove(&id).unwrap().timed_out,
        "a late folder reply must not start transferring contents"
    );
}

fn large_copy(count: usize) -> (PendingCopy, Inventory, Instant) {
    let (small, inv, now) = fixture(false);
    let mut source = small.source;
    source.items = (0..count)
        .map(|i| TaskItem {
            item_id: Uuid::from_u128(1000 + i as u128),
            name: format!("Item {i}"),
            asset_type: 7,
            inv_type: 7,
            ..Default::default()
        })
        .collect();
    let mut copy = PendingCopy::new(small.request, small.folder, &source, now, None);
    copy.activate(now);
    (copy, inv, now)
}

#[test]
fn contents_copy_large_transfer_queues_every_request_once_without_refills() {
    let (mut copy, mut inv, now) = large_copy(5506);
    let batch = copy.batch().unwrap();
    assert_eq!(batch.items.len(), 5506);
    copy.record_batch(&batch, now);
    assert_eq!(copy.sent, 5506);
    assert_eq!(copy.progress.dispatched(), 0);
    assert!(copy.batch().is_none());
    let mut dispatched = HashSet::new();
    for item in &batch.items {
        assert!(dispatched.insert(item.item_id));
        assert!(copy.progress.dispatch(|| {}));
    }
    let time = now + Duration::from_millis(4 * 5506);
    assert_eq!(copy.progress.dispatched(), 5506);
    assert_eq!(copy.poll(&inv, time), CopyState::Pending);
    assert_eq!(copy.matched, 0);
    assert!(copy.batch().is_none());
    for item in &batch.items {
        receive(&mut inv, copy.folder, 10000 + item.item_id.as_u128(), &item.name, 7, 7);
    }
    assert_eq!(copy.poll(&inv, time), CopyState::Complete);
}

#[test]
fn contents_copy_stalled_batch_is_reconciled_without_resending_or_counting_unsent_items() {
    let (mut copy, mut inv, now) = large_copy(32);
    copy.wear = Some(WearMode::Append);
    let batch = copy.batch().unwrap();
    record_dispatched(&mut copy, &batch, now);
    receive(&mut inv, copy.folder, 20000, "Item 31", 7, 7);
    assert_eq!(copy.poll(&inv, now), CopyState::Pending);
    assert_eq!(copy.matched, 0);
    assert!(!copy.reconcile_due(now + COPY_RECONCILE - Duration::from_millis(1), false));
    assert!(copy.reconcile_due(now + COPY_RECONCILE, false));
    assert!(copy.batch().is_none());
    copy.last_read = Some(now + COPY_RECONCILE);
    assert!(!copy.reconcile_due(now + COPY_RECONCILE, false));
    inv.mark_unread([copy.folder]);
    inv.request(copy.folder);
    assert_eq!(inv.queue, [(copy.folder, false)]);
    let items = batch
        .items
        .iter()
        .enumerate()
        .map(|(i, item)| InvItem {
            id: Uuid::from_u128(30000 + i as u128),
            parent: copy.folder,
            name: item.name.clone(),
            asset_type: 7,
            inv_type: 7,
            ..Default::default()
        })
        .collect();
    inv.apply(vec![aurora_net::inventory::FolderContents {
        folder_id: copy.folder,
        owner_id: Uuid::nil(),
        version: 1,
        folders: Vec::new(),
        items,
    }]);
    assert_eq!(copy.poll(&inv, now + COPY_RECONCILE), CopyState::Pending);
    assert_eq!(copy.matched, COPY_WINDOW);
    let next = copy.batch().unwrap();
    assert_eq!(next.items[0].item_id, Uuid::from_u128(1016));
    record_dispatched(&mut copy, &next, now + COPY_RECONCILE);
    assert_eq!(copy.poll(&inv, now + COPY_RECONCILE + COPY_TIMEOUT), CopyState::Timeout);
    assert_eq!(copy.matched, COPY_WINDOW);
    assert!(copy.batch().is_none());
}

#[test]
fn a_queued_copy_has_no_transfer_deadline_until_it_is_activated() {
    let (mut copy, inv, now) = large_copy(32);
    copy.active = false;
    let later = now + COPY_TIMEOUT * 2;
    assert_eq!(copy.poll(&inv, later), CopyState::Pending);
    assert!(copy.batch().is_none());
    copy.activate(later);
    assert!(copy.batch().is_some());
    assert_eq!(copy.poll(&inv, later), CopyState::Pending);
}

#[test]
fn contents_copy_dispatches_around_one_missing_arrival_without_resending() {
    let (mut copy, mut inv, now) = large_copy(534);
    let mut dispatched = HashSet::new();
    let mut time = now;
    let missing = copy.source.items[0].item_id;
    let batch = copy.batch().unwrap();
    assert_eq!(batch.items.len(), 534);
    copy.record_batch(&batch, now);
    for item in batch.items {
        assert!(dispatched.insert(item.item_id), "no request may be resent");
        assert!(copy.progress.dispatch(|| {}));
        time += Duration::from_millis(150);
        if item.item_id != missing {
            receive(&mut inv, copy.folder, 10000 + item.item_id.as_u128(), &item.name, 7, 7);
        }
        assert_eq!(copy.poll(&inv, time), CopyState::Pending);
    }
    assert_eq!(copy.sent, 534);
    assert_eq!(copy.progress.dispatched(), 534);
    assert_eq!(copy.matched, 533);
    assert_eq!(dispatched.len(), 534);
    assert!(time.duration_since(now) > COPY_TIMEOUT);
    assert!(copy.batch().is_none());
    assert_eq!(copy.poll(&inv, time + COPY_TIMEOUT - Duration::from_millis(1)), CopyState::Pending);
    assert_eq!(copy.poll(&inv, time + COPY_TIMEOUT), CopyState::Timeout);
}

#[test]
fn contents_copy_interrupted_dispatch_does_not_count_queued_items() {
    let (mut copy, mut inv, now) = large_copy(32);
    let first = copy.batch().unwrap();
    copy.record_batch(&first, now);
    assert!(copy.progress.dispatch(|| {}));
    receive(&mut inv, copy.folder, 90001, &first.items[0].name, 7, 7);
    copy.progress.cancel();
    assert_eq!(copy.poll(&inv, now), CopyState::Interrupted);
    assert_eq!(copy.matched, 1);
    assert_eq!(copy.progress.dispatched(), 1);
    assert_eq!(copy.sent, 32);
    assert!(copy.batch().is_none());
    assert!(!copy.progress.dispatch(|| panic!("cancelled requests must not be sent")));
}

#[test]
fn contents_copy_requires_a_fresh_source_listing_to_confirm_a_move() {
    let (mut copy, mut inv, now) = large_copy(1);
    copy.source.transfer.moved = vec![copy.source.items[0].item_id];
    let batch = copy.batch().unwrap();
    copy.record_batch(&batch, now);
    receive(&mut inv, copy.folder, 90001, &batch.items[0].name, 7, 7);
    assert_eq!(copy.poll(&inv, now), CopyState::Pending);
    assert!(!copy.source_read_due(now));
    assert!(copy.progress.dispatch(|| {}));
    assert_eq!(copy.poll(&inv, now), CopyState::Pending);
    receive(&mut inv, copy.folder, 90002, &batch.items[0].name, 7, 7);
    assert_eq!(copy.poll(&inv, now), CopyState::Pending);
    assert!(copy.source_read_due(now));
    assert_eq!(copy.received(), 0);
    copy.observe_source_listing(&[], now);
    assert_eq!(copy.received(), 0, "an earlier listing cannot confirm this batch");
    copy.source_read = SourceRead::Pending;
    let response = now + Duration::from_secs(12);
    assert!(!copy.source_read_due(now + COPY_RECONCILE));
    assert!(!copy.source_read_due(response));
    copy.observe_source_listing(&batch.items, response);
    assert_eq!(
        copy.poll(&inv, response),
        CopyState::Pending,
        "a matching destination entry is only provisional"
    );
    assert!(!copy.source_read_due(response + COPY_RECONCILE - Duration::from_millis(1)));
    copy.observe_source_listing(&[], response);
    assert_eq!(copy.received(), 0, "an unrequested listing cannot confirm the move");
    let retry = response + COPY_RECONCILE;
    assert!(copy.source_read_due(retry));
    copy.source_read = SourceRead::Pending;
    let complete = retry + Duration::from_secs(12);
    assert!(!copy.source_read_due(complete));
    copy.observe_source_listing(&[], complete);
    assert_eq!(copy.poll(&inv, complete), CopyState::Complete);
    assert_eq!(copy.progress.dispatched(), 1);
}

#[test]
fn contents_copy_retries_source_confirmation_after_timeout_without_resending_moves() {
    let (mut copy, mut inv, now) = large_copy(32);
    copy.source.transfer.moved = vec![copy.source.items[0].item_id];
    let batch = copy.batch().unwrap();
    record_dispatched(&mut copy, &batch, now);
    for (i, item) in batch.items.iter().enumerate() {
        receive(&mut inv, copy.folder, 90000 + i as u128, &item.name, 7, 7);
    }
    assert_eq!(copy.poll(&inv, now), CopyState::Pending);
    assert!(copy.source_read_due(now));
    copy.source_read = SourceRead::Pending;
    let object = copy.source.object;
    let mut copies = ContentsCopies::default();
    copies.copies.push(copy);
    let timeout = now + Duration::from_secs(30);
    copies.source_read_failed(Uuid::from_u128(99999), timeout);
    assert_eq!(copies.copies[0].source_read, SourceRead::Pending);
    assert!(!copies.copies[0].source_read_due(timeout));
    copies.source_read_failed(object, timeout);
    let copy = &mut copies.copies[0];
    assert!(!copy.source_read_due(timeout + COPY_RECONCILE - Duration::from_millis(1)));
    let retry = timeout + COPY_RECONCILE;
    assert!(copy.source_read_due(retry));
    assert!(copy.batch().is_none());
    copy.source_read = SourceRead::Pending;
    let complete = retry + Duration::from_secs(12);
    assert!(!copy.source_read_due(complete));
    copy.observe_source_listing(&batch.items[1..], complete);
    assert_eq!(copy.poll(&inv, complete), CopyState::Pending);
    assert_eq!(copy.progress.dispatched(), COPY_WINDOW);
    assert_eq!(copy.received(), COPY_WINDOW);
    assert_eq!(copy.batch().unwrap().items[0].item_id, copy.source.items[COPY_WINDOW].item_id);
}

#[test]
fn contents_copy_mixed_and_wear_requests_keep_full_batch_confirmation() {
    for wear in [false, true] {
        let (mut copy, mut inv, now) = large_copy(32);
        if wear {
            copy.wear = Some(WearMode::Append);
        } else {
            copy.source.transfer.moved = vec![copy.source.items[0].item_id];
        }
        let batch = copy.batch().unwrap();
        record_dispatched(&mut copy, &batch, now);
        for (i, item) in batch.items.iter().enumerate().skip(1) {
            receive(&mut inv, copy.folder, 20000 + i as u128, &item.name, 7, 7);
        }
        assert_eq!(copy.poll(&inv, now), CopyState::Pending);
        assert_eq!(copy.matched, COPY_WINDOW - 1);
        assert!(copy.batch().is_none());
        assert!(!copy.source_read_due(now));
        receive(&mut inv, copy.folder, 20000, &batch.items[0].name, 7, 7);
        assert_eq!(copy.poll(&inv, now), CopyState::Pending);
        if !wear {
            assert!(copy.batch().is_none());
            assert!(copy.source_read_due(now));
            copy.source_read = SourceRead::Pending;
            copy.observe_source_listing(&batch.items[1..], now);
        }
        assert_eq!(copy.batch().unwrap().items.len(), COPY_WINDOW);
    }
}

#[test]
fn contents_copy_duplicate_refusal_covers_confirmation_creation_and_queued_transfers() {
    let (copy, _, now) = large_copy(32);
    let object = copy.source.object;
    let other = Uuid::from_u128(999);
    let mut copies = ContentsCopies::default();
    assert!(!copies.object_pending(object));
    copies.confirm = Some(CopyConfirm {
        request: copy.source.clone(),
        ignore: false,
    });
    assert!(copies.object_pending(object));
    assert!(!copies.object_pending(other));
    copies.confirm = None;
    copies.folders.insert(
        copy.request,
        FolderCreation {
            request: copy.source.clone(),
            folder: copy.folder,
            since: now,
            timed_out: false,
            main_region: None,
            region_changed: false,
        },
    );
    assert!(copies.object_pending(object));
    assert!(!copies.object_pending(other));
    copies.expired_folders(now + COPY_TIMEOUT);
    assert!(!copies.object_pending(object), "late folder replies cannot dispatch");
    assert!(copies.owns(copy.request));
    let mut copy = copy;
    copy.active = false;
    copies.copies.push(copy);
    assert!(copies.object_pending(object), "queued copies also block a duplicate");
    copies.copies[0].activate(now);
    assert!(copies.object_pending(object));
    assert!(!copies.object_pending(other));
    copies.copies.clear();
    assert!(!copies.object_pending(object));
}

#[test]
fn contents_copy_dispatch_rechecks_permissions_and_queues_only_the_requested_items() {
    use crate::build::{BuildTool, task_inventory};
    use aurora_net::build::{BuildCmd, perm};
    let (copy, inv, _) = large_copy(32);
    let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    for event in crate::demo::events() {
        world.apply(event);
    }
    world.inventory = inv;
    let idx = world.objects.index_of_uuid(&crate::demo::action_id(118)).unwrap();
    let agent = world.agent_id;
    let object = world.objects.get_mut(idx).unwrap();
    object.owner_id = agent;
    let object_id = object.full_id;
    let key = object.key;
    let mut source = copy.source;
    source.object = object_id;
    for item in &mut source.items {
        item.parent_id = object_id;
        item.owner_id = agent;
        item.owner_mask = perm::COPY | perm::TRANSFER;
    }
    source.transfer = task_inventory::contents_transfer(&world, object_id, &source.items, true).unwrap();
    let now = Instant::now();
    let mut copy = PendingCopy::new(copy.request, copy.folder, &source, now, None);
    copy.activate(now);
    let mut build = BuildTool::default();
    build.on_task_inventory(&world, object_id, Some(1), source.items.clone());
    build.out.clear();
    let all = dispatch_contents_batch(&mut build, &world, copy.folder, copy.batch().unwrap(), &copy.progress).unwrap();
    assert_eq!(all.items.len(), 32);
    assert_eq!(build.out.len(), 32);
    build.out.clear();

    // Arrival-confirmed wear batches still recheck changed permissions before dispatch.
    copy.wear = Some(WearMode::Append);
    let batch = dispatch_contents_batch(&mut build, &world, copy.folder, copy.batch().unwrap(), &copy.progress).unwrap();
    assert_eq!(build.out.len(), COPY_WINDOW);
    for (command, item) in build.out.iter().zip(&batch.items) {
        assert!(
            matches!(command, NetCommand::Build(BuildCmd::MoveTaskInventory { handle, local_id, item_id, folder_id, progress: Some(progress) })
            if *handle == key.region && *local_id == key.local_id && *item_id == item.item_id
                && *folder_id == copy.folder && Arc::ptr_eq(progress, &copy.progress))
        );
    }
    record_dispatched(&mut copy, &batch, now);
    for (i, item) in batch.items.iter().enumerate() {
        receive(&mut world.inventory, copy.folder, 30000 + i as u128, &item.name, 7, 7);
    }
    assert_eq!(copy.poll(&world.inventory, now), CopyState::Pending);
    let next = copy.batch().unwrap();
    assert_eq!(next.items[0].item_id, source.items[COPY_WINDOW].item_id);
    let mut queued = PendingCopy::new(copy.request, copy.folder, &next, now, None);
    queued.record_batch(&next, now);
    let mut copies = ContentsCopies::default();
    copies.copies.push(queued);
    copies.observe_source_listing(&build, &world, object_id, &source.items, now);
    assert!(!copies.copies[0].progress.cancelled());

    source.items[COPY_WINDOW].owner_mask &= !perm::COPY;
    copies.observe_source_listing(&build, &world, object_id, &source.items, now);
    assert_eq!(copies.copies[0].progress.interruption(), Some(TaskMoveInterruption::SourceChanged));
    build.on_task_inventory(&world, object_id, Some(2), source.items);
    build.out.clear();
    assert!(dispatch_contents_batch(&mut build, &world, copy.folder, next, &copy.progress).is_err());
    assert!(
        build.out.is_empty(),
        "an unapproved move must refuse the batch before sending anything"
    );
    assert!(!queue_copied_source_refresh(&mut build, &world, &copy));
    assert!(build.out.is_empty(), "copyable items do not require a source readback");

    let approved = refresh_copy(copy.batch().unwrap(), &build, &world).unwrap();
    assert_eq!(approved.transfer.moved, [copy.source.items[COPY_WINDOW].item_id]);
    let mut moved_copy = PendingCopy::new(copy.request, copy.folder, &approved, now, None);
    moved_copy.activate(now);
    let batch = dispatch_contents_batch(&mut build, &world, copy.folder, moved_copy.batch().unwrap(), &moved_copy.progress).unwrap();
    record_dispatched(&mut moved_copy, &batch, now);
    build.out.clear();
    assert!(queue_copied_source_refresh(&mut build, &world, &moved_copy));
    assert!(
        matches!(build.out.as_slice(), [NetCommand::Build(BuildCmd::RequestTaskInventory { handle, local_id, object_id: source })]
        if *handle == key.region && *local_id == key.local_id && *source == object_id)
    );
}

#[test]
fn contents_copy_dispatching_does_not_extend_the_last_arrival_deadline() {
    let (mut copy, mut inv, now) = large_copy(32);
    let first = copy.batch().unwrap();
    copy.record_batch(&first, now);
    assert!(copy.progress.dispatch(|| {}));
    let arrived_at = now + Duration::from_secs(1);
    receive(&mut inv, copy.folder, 90001, &first.items[0].name, 7, 7);
    assert_eq!(copy.poll(&inv, arrived_at), CopyState::Pending);
    assert!(copy.batch().is_none());
    assert!(copy.progress.dispatch(|| {}));
    assert_eq!(copy.poll(&inv, arrived_at + Duration::from_secs(5)), CopyState::Pending);
    assert_eq!(copy.poll(&inv, arrived_at + COPY_TIMEOUT), CopyState::Timeout);
}

#[test]
fn contents_copy_snapshot_regression_does_not_reset_inactivity() {
    let (mut copy, mut inv, now) = fixture(false);
    let folder = copy.folder;
    let received_at = now + Duration::from_secs(1);
    receive(&mut inv, folder, 90001, "Instructions", 7, 7);
    assert_eq!(copy.poll(&inv, received_at), CopyState::Pending);
    assert_eq!(copy.matched, 1);
    inv.remove(&[Uuid::from_u128(90001)]);
    assert_eq!(copy.poll(&inv, received_at + Duration::from_secs(10)), CopyState::Pending);
    assert_eq!(copy.matched, 1);
    receive(&mut inv, folder, 90001, "Instructions", 7, 7);
    assert_eq!(copy.poll(&inv, received_at + Duration::from_secs(20)), CopyState::Pending);
    assert_eq!(copy.matched, 1);
    assert_eq!(copy.since, received_at);
    assert_eq!(copy.poll(&inv, received_at + COPY_TIMEOUT), CopyState::Timeout);
}

#[test]
fn contents_copy_final_dispatch_survives_circuit_change_until_arrivals_complete() {
    let (mut copy, mut inv, now) = fixture(false);
    assert_eq!(copy.progress.dispatched(), copy.count);
    copy.progress.interrupt(TaskMoveInterruption::CircuitChanged);
    assert_eq!(copy.progress.interruption(), None);
    assert!(!copy.progress.cancelled());
    let folder = copy.folder;
    receive(&mut inv, folder, 90001, "Instructions", 7, 7);
    assert_eq!(copy.poll(&inv, now + Duration::from_secs(1)), CopyState::Pending);
    assert_eq!(copy.matched, 1);
    receive(&mut inv, folder, 90002, "Instructions", 7, 7);
    receive(&mut inv, folder, 90003, "Outfit", 5, 18);
    assert_eq!(copy.poll(&inv, now + Duration::from_secs(2)), CopyState::Complete);
    assert_eq!(copy.matched, copy.count);
}

#[test]
fn contents_copy_final_dispatch_survives_cancellation_until_arrival_timeout() {
    let (mut copy, mut inv, now) = fixture(false);
    assert_eq!(copy.progress.dispatched(), copy.count);
    copy.progress.interrupt(TaskMoveInterruption::CircuitChanged);
    assert_eq!(copy.progress.interruption(), None);
    // Even a stopped local ticket must not turn missing arrivals into a
    // dispatch interruption once every original request has left.
    copy.progress.cancel();
    let folder = copy.folder;
    let received_at = now + Duration::from_secs(1);
    receive(&mut inv, folder, 90001, "Instructions", 7, 7);
    assert_eq!(copy.poll(&inv, received_at), CopyState::Pending);
    assert_eq!(
        copy.poll(&inv, received_at + COPY_TIMEOUT - Duration::from_millis(1)),
        CopyState::Pending
    );
    assert_eq!(copy.poll(&inv, received_at + COPY_TIMEOUT), CopyState::Timeout);
    assert_eq!(copy.matched, 1);
    assert_eq!(copy.progress.dispatched(), copy.count);
}

#[test]
fn contents_copy_timeout_notification_reports_missing_items() {
    for received in [1, 2] {
        let (mut copy, mut inv, now) = fixture(false);
        let received_at = now + Duration::from_secs(1);

        for item in 0..received {
            receive(&mut inv, copy.folder, 90001 + item as u128, "Instructions", 7, 7);
        }

        assert_eq!(copy.poll(&inv, received_at), CopyState::Pending);
        assert_eq!(copy.poll(&inv, received_at + COPY_TIMEOUT), CopyState::Timeout);
        assert_eq!(copy.matched, received);
        assert_eq!(
            copy.timeout_message(),
            aurora_i18n::tr!(
                "contents-copy-timeout-unconfirmed",
                folder = "Box",
                missing = 3 - received,
                count = 3
            )
        );
    }
}

#[test]
fn contents_copy_arrival_confirmed_batches_refill_at_the_next_frame() {
    for cadence in [Duration::from_millis(16), Duration::from_millis(100)] {
        for wear in [false, true] {
            let (mut copy, mut inv, now) = large_copy(48);
            if wear {
                copy.wear = Some(WearMode::Append);
            } else {
                copy.source.transfer.moved = vec![copy.source.items[0].item_id];
            }
            let mut time = now;
            let mut seen = HashSet::new();
            for batch_index in 0..3 {
                let mut batch = copy.batch().unwrap();
                assert_eq!(batch.items.len(), COPY_WINDOW);
                // As dispatch_contents_batch does, record only moves in this batch.
                batch.transfer.moved.retain(|id| batch.items.iter().any(|item| item.item_id == *id));
                copy.record_batch(&batch, time);
                for item in &batch.items {
                    assert!(seen.insert(item.item_id));
                    assert!(copy.progress.dispatch(|| {}));
                    receive(&mut inv, copy.folder, 10000 + item.item_id.as_u128(), &item.name, 7, 7);
                    assert!(copy.batch().is_none(), "unobserved arrivals must not refill the queue");
                }
                time += cadence;
                let expected = if batch_index == 2 {
                    CopyState::Complete
                } else {
                    CopyState::Pending
                };
                assert_eq!(copy.poll(&inv, time), expected);
                if copy.source_read_due(time) {
                    copy.source_read = SourceRead::Pending;
                    copy.observe_source_listing(&batch.items[1..], time);
                }
                assert_eq!(copy.received(), (batch_index + 1) * COPY_WINDOW);
                assert_eq!(copy.batch().is_some(), batch_index != 2);
            }
            assert_eq!(seen.len(), copy.count);
            assert_eq!(copy.progress.dispatched(), copy.count);
        }
    }
}

#[test]
fn contents_copy_removed_receipts_do_not_block_refill() {
    let (mut copy, mut inv, now) = large_copy(33);
    copy.wear = Some(WearMode::Append);
    for batch_number in 0..2 {
        let batch = copy.batch().unwrap();
        record_dispatched(&mut copy, &batch, now);
        for (index, item) in batch.items.iter().enumerate() {
            receive(
                &mut inv,
                copy.folder,
                90000 + (batch_number * COPY_WINDOW + index) as u128,
                &item.name,
                7,
                7,
            );
        }
        assert_eq!(copy.poll(&inv, now), CopyState::Pending);
        if batch_number == 0 {
            inv.remove(&[Uuid::from_u128(90000)]);
        }
    }
    assert_eq!(copy.matched, 32);
    assert_eq!(copy.batch().unwrap().items.len(), 1);
}

#[test]
fn contents_copy_known_destination_can_recover_from_a_failed_refresh() {
    let (mut copy, mut inv, now) = fixture(false);
    assert_eq!(copy.poll(&inv, now), CopyState::Pending);
    inv.mark_unread([copy.folder]);
    inv.failed(&[copy.folder]);
    assert_eq!(copy.poll(&inv, now + COPY_RECONCILE), CopyState::Pending);
    assert!(copy.reconcile_due(now + COPY_RECONCILE, true));
    inv.retry(copy.folder);
    assert_eq!(inv.queue, [(copy.folder, false)]);
    inv.folders.get_mut(&copy.folder).unwrap().state = FetchState::Fetched;
    receive(&mut inv, copy.folder, 90001, "Instructions", 7, 7);
    receive(&mut inv, copy.folder, 90002, "Instructions", 7, 7);
    receive(&mut inv, copy.folder, 90003, "Outfit", 5, 18);
    assert_eq!(copy.poll(&inv, now + COPY_RECONCILE), CopyState::Complete);
}

#[test]
fn contents_copy_waiting_transfer_keeps_its_original_region() {
    let (copy, _inv, now) = fixture(false);
    let waiting = PendingCopy::new(copy.request, copy.folder, &copy.source, now, Some(1));
    let mut copies = ContentsCopies::default();
    copies.copies.push(waiting);
    let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    world.main_region = Some(1);
    copies.recheck_dispatch_context(&world);
    assert!(!copies.copies[0].progress.cancelled());
    world.main_region = Some(2);
    copies.recheck_dispatch_context(&world);
    assert_eq!(copies.copies[0].progress.interruption(), Some(TaskMoveInterruption::CircuitChanged));
    world.main_region = Some(1);
    copies.recheck_dispatch_context(&world);
    assert!(copies.copies[0].progress.cancelled());
}

#[test]
fn contents_copy_can_submit_when_the_first_destination_listing_failed() {
    let (mut copy, mut inv, now) = large_copy(1);
    inv.mark_unread([copy.folder]);
    inv.failed(&[copy.folder]);
    assert_eq!(copy.poll(&inv, now), CopyState::Pending);
    let batch = copy.batch().unwrap();
    record_dispatched(&mut copy, &batch, now);
    receive(&mut inv, copy.folder, 90001, &batch.items[0].name, 7, 7);
    assert_eq!(copy.poll(&inv, now), CopyState::Pending);
    let retry = now + COPY_RECONCILE;
    assert!(copy.reconcile_due(retry, true));
    inv.retry(copy.folder);
    let item = inv.items[&Uuid::from_u128(90001)].clone();
    inv.apply(vec![aurora_net::inventory::FolderContents {
        folder_id: copy.folder,
        owner_id: Uuid::nil(),
        version: 1,
        folders: Vec::new(),
        items: vec![item],
    }]);
    assert_eq!(copy.poll(&inv, retry), CopyState::Complete);
}
