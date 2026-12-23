// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llviewerobject.cpp, newview/llviewerobject.h,
//   llprimitive/object_flags.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Offline worn object (AURORA_DEMO_WORN): a two-prim linkset on the back
//! of our avatar, with the flags and the inventory item the menus of worn
//! objects depend on. It goes through the same ObjectUpdate, selection and
//! touch paths as an attachment of the grid. Its `inventory`, `library`
//! and `sound` modes double-click inventory rows (`double_clicks`).
use super::*;
use aurora_net::inventory::InvItem;

pub const ROOT: u32 = 9300;
pub const CHILD: u32 = 9301;
/// Spine: behind the avatar, in view of the default camera.
const POINT: u8 = 9;

/// The two prims of the backpack, root first, rezzed with these local ids
/// on `point`; their object ids follow the local ids, like a new rez.
fn linkset(root_id: u32, point: u8) -> Vec<ObjectUpdate> {
    let mut root = prim(
        root_id,
        Vec3::new(-0.24, 0.0, 0.1),
        Quat::IDENTITY,
        Vec3::new(0.16, 0.36, 0.44),
        shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0),
        te([0.545, 0.361, 0.965, 1.0], 0, false, 0.0),
        ExtraParams::default(),
        "",
    );
    root.parent_id = 9000;
    root.state = point.rotate_left(4);
    root.owner_id = DEMO_AGENT;
    // move, touch, ours, owned, copy, modify (object_flags.h)
    root.update_flags = (1 << 8) | (1 << 7) | (1 << 5) | (1 << 4) | (1 << 3) | (1 << 2);
    root.name_values = format!("AttachItemID STRING RW SV {}", item_id());
    let mut child = prim(
        root_id + (CHILD - ROOT),
        Vec3::new(0.0, 0.0, 0.3),
        Quat::from_rotation_z(0.6),
        Vec3::splat(0.16),
        shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0),
        te([0.369, 0.918, 0.831, 1.0], 0, false, 0.0),
        ExtraParams::default(),
        "",
    );
    child.parent_id = root_id;
    child.owner_id = DEMO_AGENT;
    child.update_flags = root.update_flags & !(1 << 7);
    vec![root, child]
}

/// The backpack of `AURORA_DEMO_WORN=freeze-other`, worn on the chest of
/// another resident (`wearer`, its avatar's local id; `owner`, its id), in
/// view of a camera that faces them: not ours, not movable, nothing in our
/// inventory.
pub const OTHER_ROOT: u32 = 9310;

pub fn worn_by(wearer: u32, owner: Uuid) -> NetEvent {
    // Chest, in front of it
    let mut objects = linkset(OTHER_ROOT, 1);
    objects[0].position.x = -objects[0].position.x;
    for o in &mut objects {
        o.owner_id = owner;
        // touch only (object_flags.h FLAGS_HANDLE_TOUCH)
        o.update_flags &= 1 << 7;
    }
    objects[0].parent_id = wearer;
    objects[0].name_values = String::new();
    NetEvent::ObjectUpdates { handle: HANDLE, objects }
}

pub fn root() -> ObjectUpdate {
    linkset(ROOT, POINT).swap_remove(0)
}

/// The temporary attachment of `AURORA_DEMO_WORN=temporary`: the backpack's
/// shape as an experience attaches it to the left hand, with no item of
/// ours: its AttachItemID is its own object id (LLViewerObject::isTempAttachment).
pub const TEMPORARY: u32 = 9320;

pub fn temporary() -> Vec<ObjectUpdate> {
    let mut objects = linkset(TEMPORARY, 5);
    objects[0].name_values = format!("AttachItemID STRING RW SV {}", objects[0].full_id);
    objects
}

/// The temporary attachment in the demo's AttachmentResources answer, which
/// names it, when `AURORA_DEMO_WORN=temporary`.
pub fn temporary_resources() -> Option<aurora_net::land::ScriptAttachment> {
    matches!(std::env::var("AURORA_DEMO_WORN").as_deref(), Ok("temporary" | "temporary-outfit")).then(|| {
        aurora_net::land::ScriptAttachment {
            location: "Left Hand".into(),
            objects: vec![aurora_net::land::ScriptObject {
                id: temporary()[0].full_id,
                name: aurora_i18n::tr!("demo-worn-temporary-name").into(),
                owner: DEMO_AGENT,
                group_owned: false,
                memory: 64 * 1024,
                urls: 0,
                location: None,
            }],
        }
    })
}

pub fn events() -> Vec<NetEvent> {
    if matches!(std::env::var("AURORA_DEMO_WORN").as_deref(), Ok("cube-move" | "cube-orbit")) {
        let mut cube = linkset(ROOT, 2).swap_remove(0);
        cube.position = Vec3::new(0.00022, -0.13038, -0.03169);
        cube.scale = Vec3::splat(0.024);
        cube.rotation = Quat::from_euler(glam::EulerRot::ZYX, 1.59, -1.06, -0.016);
        return vec![NetEvent::ObjectUpdates {
            handle: HANDLE,
            objects: vec![cube],
        }];
    }
    vec![NetEvent::ObjectUpdates {
        handle: HANDLE,
        objects: linkset(ROOT, POINT),
    }]
}

/// #1694: a small two-prim book on Right Hand. Only the attachment point
/// is keyed; the wrist itself stays in the ordinary standing pose.
pub fn animated_events() -> Vec<NetEvent> {
    let mut objects = linkset(ROOT, 6);
    objects[0].position = Vec3::ZERO;
    objects[0].scale = Vec3::new(0.08, 0.3, 0.4);
    objects[1].position = Vec3::new(0.05, 0.0, 0.0);
    objects[1].rotation = Quat::IDENTITY;
    objects[1].scale = Vec3::new(0.04, 0.27, 0.36);
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}

pub const POINT_ANIMATION: Uuid = Uuid::from_u128(0xA0E0_1694_0000_0000_0000_0000_0000_0001);

pub fn point_animation() -> aurora_assets::Animation {
    use aurora_assets::anim::{JointMotion, PosKey, RotKey};
    let mut anim = idle_animation();
    anim.joints.push(JointMotion {
        joint_name: "Right Hand".into(),
        priority: 4,
        rot_keys: [(0.0, 0.0), (2.0, 2.5), (4.0, 0.0)]
            .into_iter()
            .map(|(time, angle)| RotKey {
                time,
                rotation: Quat::from_rotation_y(angle),
            })
            .collect(),
        pos_keys: [(0.0, Vec3::ZERO), (2.0, Vec3::new(0.6, 0.0, 0.8)), (4.0, Vec3::ZERO)]
            .into_iter()
            .map(|(time, position)| PosKey { time, position })
            .collect(),
    });
    anim
}

/// The inventory item of the worn object ("Demo backpack"): the object id
/// of its first rez.
pub fn item_id() -> Uuid {
    Uuid::from_u128(0xA0E0_0000_0000_0000_0000_0000_0000_0000 | ROOT as u128)
}

/// The demo server's answer to RezMultipleAttachmentsFromInv for the
/// backpack, as the simulator's: the linkset rezzed again from its asset,
/// under new local ids and object ids, its AttachItemID the item, on the
/// point asked for (0: the point it was last worn on). `None` for another item.
pub fn rez(item: &aurora_net::AttachRequest) -> Option<Vec<ObjectUpdate>> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(ROOT + 100);
    if item.item_id != item_id() {
        return None;
    }
    let point = if item.point == 0 { POINT } else { item.point };
    Some(linkset(NEXT.fetch_add(2, Ordering::Relaxed), point))
}

/// Library hat, shirt and shape of `AURORA_DEMO_WORN=library`.
const LIBRARY: [u128; 3] = [9_310_001, 9_310_002, 9_310_003];
/// The chime of `AURORA_DEMO_WORN=sound`.
const SOUND: u128 = 9_310_004;

/// The inventory rows a mode double-clicks: (first frame, item). Two
/// clicks a frame apart, and every pair far enough from the next one not
/// to count as a triple click.
pub fn double_clicks(mode: &str) -> Vec<(u64, Uuid)> {
    match mode {
        "inventory" => vec![(700, item_id()), (900, item_id())],
        "library" => [700, 800, 900].into_iter().zip(LIBRARY.map(Uuid::from_u128)).collect(),
        "sound" => vec![(700, Uuid::from_u128(SOUND))],
        _ => Vec::new(),
    }
}

fn demo_item(id: u128, parent: Uuid, owner: Uuid, name: &str, asset_type: i32, inv_type: i32, flags: u32) -> InvItem {
    InvItem {
        id: Uuid::from_u128(id),
        parent,
        asset_id: Uuid::from_u128(id + 1_000),
        name: name.into(),
        asset_type,
        inv_type,
        flags,
        creator: owner,
        owner,
        base_mask: 0x7fffffff,
        owner_mask: 0x7fffffff,
        next_owner_mask: 0x7fffffff,
        ..Default::default()
    }
}

/// `AURORA_DEMO_WORN=library`: a hat, a shirt and a shape in the Library,
/// to be copied into the inventory and worn by a double-click.
pub fn seed_library(world: &mut crate::world::World) {
    use crate::world::inventory::{FetchState, Folder};
    let inv = &mut world.inventory;
    if inv.lib_root.is_nil() {
        inv.lib_root = Uuid::from_u128(8003);
        inv.lib_owner = Uuid::from_u128(8004);
    }
    let root = inv.lib_root;
    inv.folders.entry(root).or_insert_with(|| Folder {
        info: aurora_net::inventory::InvFolder {
            id: root,
            name: aurora_i18n::tr!("common-library").into(),
            type_default: 8,
            version: 1,
            ..Default::default()
        },
        children: Vec::new(),
        items: Vec::new(),
        state: FetchState::Fetched,
        library: true,
    });
    let owner = inv.lib_owner;
    // what a Library item allows everyone is what the agent holds on it
    let everyone = |item: InvItem| InvItem {
        everyone_mask: item.owner_mask,
        ..item
    };
    inv.add_items(vec![
        everyone(demo_item(LIBRARY[0], root, owner, aurora_i18n::tr!("demo-library-hat"), 6, 6, 2)),
        everyone(demo_item(LIBRARY[1], root, owner, aurora_i18n::tr!("demo-library-shirt"), 5, 18, 4)),
        everyone(demo_item(
            LIBRARY[2],
            root,
            owner,
            aurora_i18n::tr!("demo-library-shape"),
            13,
            18,
            0,
        )),
    ]);
}

/// `AURORA_DEMO_WORN=sound`: a sound item playing `chime`, in the inventory.
pub fn seed_sound(world: &mut crate::world::World, chime: Uuid) {
    let inv = &mut world.inventory;
    let mut item = demo_item(SOUND, inv.root, world.agent_id, aurora_i18n::tr!("demo-trigger-sound"), 1, 1, 0);
    item.asset_id = chime;
    inv.add_items(vec![item]);
}

/// The inventory item the object is worn from, in the current outfit.
pub fn seed_inventory(world: &mut crate::world::World) {
    use crate::world::appearance::{self, Action};
    let inv = &mut world.inventory;
    appearance::seed_demo(inv, world.agent_id);
    let Some(mut item) = inv.items.values().find(|item| item.asset_type == 6).cloned() else {
        return;
    };
    item.id = root().full_id;
    item.name = aurora_i18n::tr!("demo-worn-item").into();
    item.flags = u32::from(POINT);
    let id = item.id;
    inv.add_items(vec![item]);
    let wear = Action::WearItems {
        items: vec![id],
        replace: false,
        point: 0,
    };
    if let Ok((change, _)) = appearance::plan(inv, wear, &Default::default()) {
        let _ = appearance::demo_mutate(inv, world.agent_id, &change);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::World;

    fn world() -> World {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = DEMO_AGENT;
        for ev in crate::demo::events().into_iter().chain(events()) {
            world.apply(ev);
        }
        world
    }

    fn request(point: u8) -> aurora_net::AttachRequest {
        aurora_net::AttachRequest {
            item_id: item_id(),
            owner_id: DEMO_AGENT,
            point,
            add: false,
            flags: u32::from(POINT),
            group_mask: 0,
            everyone_mask: 0,
            next_owner_mask: 0,
            name: String::new(),
            desc: String::new(),
        }
    }

    /// Detached (KillObject of its local id), then worn again from the
    /// inventory: the viewer takes the new rez, two prims on the point,
    /// whatever its new local and object ids, and a second detach finds it
    /// again by its AttachItemID.
    #[test]
    fn the_backpack_detached_then_worn_again_comes_back_with_its_prims() {
        let mut world = world();
        let kill = |world: &mut World| {
            let root = world.worn_attachment(&item_id()).expect("worn");
            let local_id = world.objects.get(root).expect("root").key.local_id;
            world.apply(NetEvent::ObjectsKilled {
                handle: HANDLE,
                local_ids: vec![local_id],
            });
            assert!(world.worn_attachment(&item_id()).is_none(), "detached");
            local_id
        };
        let first = kill(&mut world);
        assert_eq!(first, ROOT);
        assert!(world.objects.iter().all(|(_, o)| o.key.local_id != CHILD), "its child goes with it");
        for point in [0, 9] {
            let objects = rez(&request(point)).expect("the backpack");
            world.apply(NetEvent::ObjectUpdates { handle: HANDLE, objects });
            let root = world.worn_attachment(&item_id()).expect("worn again");
            let o = world.objects.get(root).expect("root");
            assert_ne!(o.key.local_id, ROOT, "a new rez");
            assert_ne!(o.full_id, item_id());
            assert_eq!(o.attachment_point(), POINT);
            assert!(o.scale.min_element() > 0.1, "its own prims, not a placeholder");
            assert_eq!(world.objects.subtree(root).len(), 2, "with its linked prim");
            kill(&mut world);
        }
        assert!(
            rez(&aurora_net::AttachRequest {
                item_id: Uuid::nil(),
                ..request(0)
            })
            .is_none()
        );
    }
}
