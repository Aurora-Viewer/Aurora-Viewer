// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/rlvhandler.cpp
//     Copyright (c) 2009-2018, Kitty Barnett
//     originally LGPL 2.1
//   [Firestorm] newview/rlvlocks.cpp
//     Copyright (c) 2009-2011, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Many RLVa commands at once (#7458): a scripted wardrobe sends hundreds of
//! them in a second, each in a message of its own. What a burst must keep:
//! the order of the replies, the locks each command was received under, a
//! locked attachment put back when it left between two messages.

use super::link_lock_tests::{folder, link, object, wear};
use crate::world::World;
use crate::world::appearance::Action;
use crate::world::inventory::FetchState;
use aurora_net::{ChatMessage, ChatSourceType, ChatType, NetCommand, NetEvent};
use std::collections::BTreeSet;
use std::sync::atomic::Ordering;
use std::time::Instant;
use uuid::Uuid;

/// The channel of the `@notify` listener.
const HEARD: i32 = 77;
/// An object of the world that only listens.
const LISTENER: Uuid = Uuid::from_u128(0x0B5E_24E2);

/// A wardrobe of three outfits under #RLV, each folder with links to two
/// objects kept outside of it, and a HUD that issues the commands. The two
/// objects of `red` are worn.
pub(super) struct Wardrobe {
    pub world: World,
    pub hud: Uuid,
    pub rlv: Uuid,
    pub red: Uuid,
    pub blue: Uuid,
    pub clothes: Uuid,
    pub red_items: [Uuid; 2],
    pub blue_items: [Uuid; 2],
}

const CHEST: u8 = 1;
const SKULL: u8 = 2;
const HUD_POINT: u8 = 35;

pub(super) fn wardrobe() -> Wardrobe {
    let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    for event in crate::demo::events() {
        world.apply(event);
    }
    world.rlva_configure(true);
    world.movement_complete = true;
    let id = Uuid::from_u128;
    let root = folder(&mut world, 0xE000, Uuid::nil(), "My Inventory", 8);
    world.inventory.root = root;
    let rlv = folder(&mut world, 0xE001, root, "#RLV", -1);
    let red = folder(&mut world, 0xE002, rlv, "red", -1);
    let blue = folder(&mut world, 0xE003, rlv, "blue", -1);
    folder(&mut world, 0xE004, rlv, "green", -1);
    let clothes = folder(&mut world, 0xE005, root, "Clothes", -1);
    let cof = folder(&mut world, 0xE006, root, "Current Outfit", 46);
    let hud_item = id(0xA100);
    world.inventory.add_items(vec![
        object(0xA100, clothes),
        object(0xA001, clothes),
        object(0xA002, clothes),
        object(0xA003, clothes),
        object(0xA004, clothes),
        link(0xB001, red, id(0xA001)),
        link(0xB002, red, id(0xA002)),
        link(0xB003, blue, id(0xA003)),
        link(0xB004, blue, id(0xA004)),
        link(0xB101, cof, id(0xA001)),
        link(0xB102, cof, id(0xA002)),
        link(0xB103, cof, hud_item),
    ]);
    let hud = wear(&mut world, hud_item, HUD_POINT);
    wear(&mut world, id(0xA001), CHEST);
    wear(&mut world, id(0xA002), SKULL);
    world.rlva_watchdog_tick(Instant::now());
    Wardrobe {
        world,
        hud,
        rlv,
        red,
        blue,
        clothes,
        red_items: [id(0xA001), id(0xA002)],
        blue_items: [id(0xA003), id(0xA004)],
    }
}

impl Wardrobe {
    /// One OwnerSay of `source`, as the session hands it over.
    pub(super) fn say_as(&mut self, source: Uuid, text: &str) {
        self.world.apply(NetEvent::Chat(ChatMessage {
            from_name: "Wardrobe".to_owned(),
            source_id: source,
            owner_id: self.world.agent_id,
            source_type: ChatSourceType::Object,
            chat_type: ChatType::OwnerSay,
            region: None,
            position: glam::Vec3::ZERO,
            message: text.to_owned(),
        }));
    }

    pub(super) fn say(&mut self, text: &str) {
        self.say_as(self.hud, text);
    }

    /// The simulator kills the object `item` is worn as.
    pub(super) fn kill(&mut self, item: Uuid) {
        let object = self.object(item);
        self.kill_object(object);
    }

    fn kill_object(&mut self, object: Uuid) {
        let index = self.world.objects.index_of_uuid(&object).expect("in the world");
        let key = self.world.objects.get(index).expect("in the world").key;
        self.world.apply(NetEvent::ObjectsKilled {
            handle: key.region,
            local_ids: vec![key.local_id],
        });
        assert!(self.world.objects.index_of_uuid(&object).is_none());
    }

    fn object(&self, item: Uuid) -> Uuid {
        let index = self.world.worn_attachment(&item).expect("worn");
        self.world.objects.get(index).expect("worn").full_id
    }

    /// The point `item` is to be put back on.
    pub(super) fn put_back(&self, item: Uuid) -> Option<u8> {
        self.world.rlva.watchdog.pending.get(&item).map(|p| p.attachment.point)
    }

    /// The replies told so far, in their order; the batches of forced wears
    /// and removals among them, taken as `App::update_rlva` does.
    pub(super) fn frames(&mut self) -> Vec<String> {
        let mut told = Vec::new();
        for _ in 0..32 {
            self.world.rlva_watchdog_tick(Instant::now());
            self.world.rlva_pending();
            for command in std::mem::take(&mut self.world.rlva.out) {
                if let NetCommand::ChatReply { channel, message } = command {
                    told.push(format!("{channel} {message}"));
                }
            }
            if !self.world.rlva.appearance.is_empty()
                && let (_, Action::Force { mut remove, wear }) = self.world.rlva.appearance.remove(0)
            {
                remove.sort_unstable();
                let mut wear: Vec<_> = wear.iter().map(|w| w.item).collect();
                wear.sort_unstable();
                let short = |ids: &[Uuid]| ids.iter().map(|id| format!("{:x}", id.as_u128())).collect::<Vec<_>>().join(" ");
                told.push(format!("off [{}] on [{}]", short(&remove), short(&wear)));
            }
        }
        assert!(self.world.rlva.pending.is_empty() && self.world.rlva.appearance.is_empty());
        told
    }
}

/// RlvHandler::processCommand (rlvhandler.cpp) runs each command as it
/// comes: a script that locks, forces and asks in one go reads its replies
/// in the order it asked, the `@notify` lines among them, each with the
/// locks held at that point. A lock set or released later changes nothing
/// for the commands before it.
#[test]
fn rlva_burst_replies_keep_the_order_of_the_commands() {
    let mut w = wardrobe();
    w.say_as(LISTENER, &format!("@notify:{HEARD}=n"));
    for text in [
        "@getstatus=1001",
        "@detachallthis:red=n",
        "@getstatus=1002",
        "@detachall:red=force",
        "@getremattachnames:torso=1003",
        "@detachallthis:red=y",
        "@getinvworn:red=1004,getremattachnames:torso=1005",
        "@detachall:red=force",
        "@attachallthis:blue=n",
        "@attachallover:blue=force",
        "@getinvworn:blue=1006",
        "@attachallthis:blue=y,attachallover:blue=force,getinv=1007",
        "@getattach:chest=1008",
        "@attachthis:green=n,getattach:stomach=1009,clear",
        "@versionnum=1010",
    ] {
        w.say(text);
    }
    let told = w.frames();
    let version = super::Command::parse("versionnum=1").and_then(|query| w.world.rlva.version.query(w.hud, &query));
    let version = format!("1010 {}", version.expect("answered"));
    assert_eq!(
        told,
        [
            "77 /notify:77=n",
            "1001 ",
            "77 /detachallthis:red=n",
            "1002 /detachallthis:red",
            // (the lock of `red` holds what is worn from it)
            "1003 ",
            "77 /detachallthis:red=y",
            "1004 |30",
            "1005 Chest",
            "77 /attachallthis:blue=n",
            "1006 |10",
            "77 /attachallthis:blue=y",
            "1007 red,blue,green",
            "1008 1",
            "77 /attachthis:green=n",
            "1009 0",
            "77 /clear",
            &version,
            // the outfit changes: nothing off nor on under the locks
            "off [a001 a002] on []",
            "off [] on [a003 a004]",
        ]
    );
}

/// The watchdog of the locks sees an attachment that left between two
/// messages of one burst, before the lock on it is released:
/// RlvAttachmentLockWatchdog::onDetach (rlvlocks.cpp) runs at the kill.
#[test]
fn rlva_burst_puts_back_a_locked_attachment_that_left_between_two_messages() {
    for lock in ["detach:chest", "detachallthis:red", "detach"] {
        let mut w = wardrobe();
        let item = w.red_items[0];
        // (with no point, the lock is the issuer's own)
        let issuer = if lock == "detach" { w.object(item) } else { w.hud };
        w.say_as(LISTENER, &format!("@notify:{HEARD}=n"));
        w.say_as(issuer, &format!("@{lock}=n"));
        w.say("@fly=n");
        w.kill(item);
        w.say("@fly=y");
        assert_eq!(w.put_back(item), Some(CHEST), "{lock}");
        w.say(&format!("@{lock}=y"));
        w.say("@getstatus=1001");
        assert_eq!(w.put_back(item), Some(CHEST), "{lock}: the lock held when it left");
        assert_eq!(w.put_back(w.red_items[1]), None);
        let told = w.frames();
        let lost = told.iter().position(|t| t.starts_with("77 /detached illegally")).expect("told");
        let released = told.iter().position(|t| t == "77 /fly=y").expect("told");
        assert!(lost == released + 1, "{lock}: {told:?}");
    }
    // nothing locks it: it stays off, whatever is locked afterwards
    let mut w = wardrobe();
    let item = w.red_items[0];
    w.say("@fly=n");
    w.kill(item);
    w.say("@fly=y");
    w.say("@detach:chest=n");
    w.frames();
    assert_eq!(w.put_back(item), None);
}

/// An object put on between two messages is judged by the locks held after
/// the next message, not by those of the next frame. The reference notes them
/// when the object arrives (onWearAttachment) and acts in
/// RlvAttachmentLockWatchdog::onAttach (rlvlocks.cpp).
#[test]
fn rlva_burst_sends_back_an_attachment_that_came_on_a_locked_point() {
    for (locked, rejected) in [("n", true), ("y", false)] {
        let mut w = wardrobe();
        let item = w.blue_items[0];
        w.say("@addattach:stomach=n");
        w.say(&format!("@addattach:stomach={locked}"));
        wear(&mut w.world, item, 28);
        w.say("@fly=n");
        w.say("@addattach:stomach=y");
        assert_eq!(w.world.rlva.watchdog.rejected.contains(&item), rejected);
    }
}

/// A child prim that locks belongs to its attachment even when it is killed
/// before it, both between two frames: its rules go with the attachment
/// (RlvHandler::onDetach matches on the remembered root).
#[test]
fn rlva_burst_binds_a_child_prim_to_its_attachment_at_its_first_command() {
    let mut w = wardrobe();
    let root = w.object(w.red_items[0]);
    let index = w.world.objects.index_of_uuid(&root).expect("worn");
    let key = w.world.objects.get(index).expect("worn").key;
    let child = Uuid::from_u128(0xC41D);
    let mut prim = crate::demo::outfit_attachment(&aurora_net::AttachRequest {
        item_id: child,
        owner_id: w.world.agent_id,
        point: CHEST,
        add: true,
        flags: 0,
        group_mask: 0,
        everyone_mask: 0,
        next_owner_mask: 0,
        name: String::new(),
        desc: String::new(),
    });
    prim.parent_id = key.local_id;
    prim.name_values.clear();
    w.world.objects.upsert(key.region, prim);
    w.say_as(child, "@fly=n");
    w.say_as(child, "@jump=n");
    w.kill_object(child);
    w.say("@unsit=n");
    assert!(
        w.world.rlva.has("fly") && w.world.rlva.has("jump"),
        "killed alone, its root still worn"
    );
    w.kill_object(root);
    assert!(!w.world.rlva.has("fly") && !w.world.rlva.has("jump"), "gone with its attachment");
    assert!(w.world.rlva.has("unsit"), "the HUD keeps its own");
}

/// An object that was refused and is gone, its link with it, is refused no
/// more: worn again once the lock is released, it stays, all of it before
/// the next frame.
#[test]
fn rlva_burst_forgets_a_refused_attachment_once_it_is_gone() {
    let mut w = wardrobe();
    let hat = Uuid::from_u128(0xA030);
    let cof_link = Uuid::from_u128(0xB030);
    let cof = crate::world::appearance::cof(&w.world.inventory).expect("COF");
    w.world.inventory.add_items(vec![object(0xA030, w.clothes)]);
    w.say("@addattach:stomach=n");
    wear(&mut w.world, hat, 28);
    w.world.inventory.add_items(vec![link(0xB030, cof, hat)]);
    w.world.rlva_watchdog_tick(Instant::now());
    assert!(w.world.rlva.watchdog.rejected.contains(&hat), "refused");
    w.kill(hat);
    w.world.rlva_watchdog_tick(Instant::now());
    assert!(w.world.rlva.watchdog.rejected.contains(&hat), "its link is still there");
    w.world.rlva.recovery.clear();
    w.world.apply(NetEvent::InventoryRemoved {
        folders: Vec::new(),
        items: vec![cof_link],
    });
    let passes = w.world.rlva.watchdog.passes;
    w.say("@addattach:stomach=y");
    assert_eq!(w.world.rlva.watchdog.passes, passes, "forgotten without the locks read again");
    wear(&mut w.world, hat, 28);
    w.world.rlva_watchdog_tick(Instant::now());
    assert!(!w.world.rlva.watchdog.rejected.contains(&hat));
    assert!(w.world.rlva.recovery.is_empty(), "{:?}", w.world.rlva.recovery);
}

/// An object that waits to be put back and leaves the inventory is waited for
/// no more, even if it is there again before the next frame.
#[test]
fn rlva_burst_forgets_an_object_to_put_back_that_left_the_inventory() {
    let mut w = wardrobe();
    let item = w.red_items[0];
    w.say("@detach:chest=n");
    w.kill(item);
    w.say("@fly=n");
    assert_eq!(w.put_back(item), Some(CHEST));
    w.say("@fly=y");
    assert_eq!(w.put_back(item), Some(CHEST), "a command alone changes nothing");
    w.world.apply(NetEvent::InventoryRemoved {
        folders: Vec::new(),
        items: vec![item],
    });
    w.say("@fly=n");
    w.world.inventory.add_items(vec![object(item.as_u128(), w.clothes)]);
    w.world.rlva_watchdog_tick(Instant::now());
    assert_eq!(w.put_back(item), None);
}

/// How many times #RLV was walked: for what is not loaded, for its links.
fn walks(w: &Wardrobe) -> [usize; 2] {
    [0, 1].map(|i| w.world.rlva.shared.walks[i].load(Ordering::Relaxed))
}

/// The burst of #7458: whatever its number of commands, #RLV is walked once
/// for its unread folders, once for its links, and what is worn is checked
/// at the frame, not at each message. A walk or a check for each command is
/// what made a burst slow.
#[test]
fn rlva_burst_walks_the_shared_folder_once() {
    let mut w = wardrobe();
    let passes = w.world.rlva.watchdog.passes;
    assert_eq!(walks(&w), [0, 0]);
    for i in 0..100 {
        w.say(["@detachallthis:red=n", "@detachallthis:red=y"][i % 2]);
        w.say(&format!("@attachthis:green=n,detach:{}=n", super::POINTS[1 + i % 30]));
        w.say(["@detachall:blue=force", "@attachallover:blue=force"][i % 2]);
        w.say("@getinvworn:blue=1001");
        // (asked between two commands, as an open window does)
        w.world.rlva_wear_locks();
    }
    assert_eq!(w.world.rlva.watchdog.passes, passes, "nothing came on nor went off");
    w.world.rlva_watchdog_tick(Instant::now());
    w.world.rlva_pending();
    assert_eq!(w.world.rlva.watchdog.passes, passes + 1, "once a frame");
    assert_eq!(walks(&w), [1, 1]);
}

fn removable(w: &Wardrobe, item: Uuid) -> bool {
    let world = &w.world;
    let removable = world.rlva_can_remove(item, Uuid::nil());
    assert_eq!(world.rlva_wear_locks().can_remove(item), removable, "the wear menus say the same");
    removable
}

/// A folder of the inventory, changed by the simulator.
fn update_folder(w: &mut Wardrobe, id: Uuid, change: impl Fn(&mut aurora_net::inventory::InvFolder)) {
    let mut info = w.world.inventory.folders[&id].info.clone();
    change(&mut info);
    w.world.apply(NetEvent::InventoryUpdated {
        folders: vec![info],
        items: Vec::new(),
        bulk: false,
    });
}

/// A step of the test below and whether the hat comes off after it.
type Step = (&'static str, fn(&mut Wardrobe), bool);

/// What is kept of #RLV follows every change the simulator tells: a lock
/// that no longer holds, or holds too much, is worse than a slow one. The
/// hat is kept outside of #RLV and worn: only its link in `blue`, which is
/// locked, holds it. No rule changes along the way.
#[test]
fn rlva_burst_locks_follow_every_inventory_change() {
    const HAT: Uuid = Uuid::from_u128(0xA010);
    const LINK: Uuid = Uuid::from_u128(0xB010);
    const INNER: Uuid = Uuid::from_u128(0xE010);
    fn moved(w: &mut Wardrobe, id: Uuid, parent: Uuid, folder: bool) {
        w.world.apply(NetEvent::InventoryMoved {
            id,
            parent,
            folder,
            name: None,
        });
    }
    let steps: [Step; 13] = [
        ("no link", |_| (), true),
        (
            "linked in the locked folder",
            |w| {
                w.world.apply(NetEvent::InventoryUpdated {
                    folders: Vec::new(),
                    items: vec![link(LINK.as_u128(), w.blue, HAT)],
                    bulk: false,
                });
            },
            false,
        ),
        ("the link moved out of it", |w| moved(w, LINK, w.red, false), true),
        ("and back", |w| moved(w, LINK, w.blue, false), false),
        ("the folder moved out of #RLV", |w| moved(w, w.blue, w.clothes, true), true),
        ("and back", |w| moved(w, w.blue, w.rlv, true), false),
        (
            "the folder renamed: the lock names nothing",
            |w| update_folder(w, w.blue, |f| f.name = "navy".into()),
            true,
        ),
        ("and back", |w| update_folder(w, w.blue, |f| f.name = "blue".into()), false),
        ("the link moved to a folder in it", |w| moved(w, LINK, INNER, false), true),
        (
            "which now names a point: it counts as the folder it is in",
            |w| update_folder(w, INNER, |f| f.name = ".(skull)".into()),
            false,
        ),
        ("and no longer", |w| update_folder(w, INNER, |f| f.name = ".skull".into()), true),
        (
            "but the older naming reads that one too",
            |w| w.world.rlva.preferences.legacy_naming = true,
            false,
        ),
        (
            "the link removed",
            |w| {
                w.world.apply(NetEvent::InventoryRemoved {
                    folders: Vec::new(),
                    items: vec![LINK],
                });
            },
            true,
        ),
    ];
    let mut w = wardrobe();
    // (the older folder names are read by default)
    w.world.rlva.preferences.legacy_naming = false;
    let inner = folder(&mut w.world, INNER.as_u128(), w.blue, "inner", -1);
    assert_eq!(inner, INNER);
    w.world.inventory.add_items(vec![object(HAT.as_u128(), w.clothes)]);
    wear(&mut w.world, HAT, SKULL);
    w.say("@detachthis:blue=n");
    let rules = w.world.rlva.revision;
    for (step, change, off) in steps {
        change(&mut w);
        assert_eq!(removable(&w, HAT), off, "{step}");
        let kept = walks(&w);
        assert_eq!(removable(&w, HAT), off, "{step}, asked again");
        assert_eq!(walks(&w), kept, "{step}: walked once");
        // the watchdog too: what a frame would hold
        w.world.rlva_watchdog_tick(Instant::now());
        w.world.rlva_watchdog_tick(Instant::now());
        let checked = w.world.rlva.watchdog.checked.as_ref().expect("checked");
        assert_eq!(!checked.locked.contains(&HAT), off, "{step}: watchdog");
    }
    assert_eq!(w.world.rlva.revision, rules);
}

/// The index of the links stands when rules come and go; the locks do not.
#[test]
fn rlva_burst_locks_follow_every_rule_and_every_worn_object() {
    let mut w = wardrobe();
    let [item, other] = w.red_items;
    assert!(removable(&w, item));
    w.say("@detachthis:red=n");
    assert!(!removable(&w, item));
    let kept = walks(&w);
    w.say("@detachthis:red=y");
    assert!(removable(&w, item));
    w.say("@detachthis:red=n,detachthis_except:red=n");
    w.say("@detachthis:blue=n");
    assert!(!removable(&w, item), "the lock was first");
    w.say("@clear=red");
    assert!(removable(&w, item));
    w.say("@detachthis:red=n");
    assert!(!removable(&w, item));
    w.say("@clear");
    assert!(removable(&w, item));
    // the folder of what is worn on a point: it is what is worn there now
    let pair = [0xA011, 0xA012].map(Uuid::from_u128);
    w.world.inventory.add_items(vec![object(0xA011, w.blue), object(0xA012, w.blue)]);
    let cof = crate::world::appearance::cof(&w.world.inventory).expect("COF");
    w.world
        .inventory
        .add_items(vec![link(0xB011, cof, pair[0]), link(0xB012, cof, pair[1])]);
    wear(&mut w.world, pair[1], 10);
    w.say("@detachthis:stomach=n");
    assert!(removable(&w, pair[1]), "nothing is worn on the stomach");
    let after = walks(&w);
    assert_eq!(after[1], kept[1] + 1, "the items added, no rule");
    wear(&mut w.world, pair[0], 28);
    assert!(!removable(&w, pair[1]), "worn there: its folder is locked");
    w.say("@detach:chest=n");
    w.kill(pair[0]);
    assert!(removable(&w, pair[1]), "taken off");
    assert!(removable(&w, other));
    assert_eq!(walks(&w), after, "the inventory did not change");
}

/// A new login brings a new inventory whose changes are counted from the
/// start again, in the same `World` with the rules still held: nothing found
/// in the old one may answer for it.
#[test]
fn rlva_burst_keeps_nothing_of_the_inventory_of_another_login() {
    let mut w = wardrobe();
    let item = w.red_items[0];
    w.say("@detachallthis:red=n");
    assert!(!removable(&w, item), "held by its link");
    w.say("@getinvworn:red=1001");
    w.world.rlva_pending();
    let old = (
        w.world.inventory.generation,
        w.world.inventory.folders.len(),
        w.world.inventory.root,
    );
    let login = crate::demo::events()
        .into_iter()
        .find(|event| matches!(event, NetEvent::LoggedIn(_)));
    w.world.apply(login.expect("a login"));
    assert!(w.world.inventory.generation < old.0, "a new count");
    // the same folders, `red` empty and not read yet
    w.world.inventory.folders.clear();
    w.world.inventory.items.clear();
    w.world.inventory.root = old.2;
    w.world.inventory.release_requests();
    w.world.inventory.queue.clear();
    for (id, parent, name) in [
        (0xE000, Uuid::nil(), "My Inventory"),
        (0xE001, old.2, "#RLV"),
        (0xE002, w.rlv, "red"),
        (0xE003, w.rlv, "blue"),
        (0xE004, w.rlv, "green"),
        (0xE005, old.2, "Clothes"),
        (0xE006, old.2, "Current Outfit"),
    ] {
        folder(&mut w.world, id, parent, name, if id == 0xE006 { 46 } else { -1 });
    }
    for n in w.world.inventory.folders.len()..old.1 {
        folder(&mut w.world, 0xEE00 + n as u128, old.2, "Other", -1);
    }
    w.world.inventory.add_items(vec![object(item.as_u128(), w.clothes)]);
    w.world.inventory.folders.get_mut(&w.red).expect("red").state = FetchState::Unknown;
    while w.world.inventory.generation < old.0 {
        w.world.inventory.server_updated(Vec::new(), Vec::new());
    }
    let new = (
        w.world.inventory.generation,
        w.world.inventory.folders.len(),
        w.world.inventory.root,
    );
    assert_eq!(new, old, "the counts alone cannot tell the two apart");
    assert_eq!(w.world.rlva.restrictions().len(), 1, "the rule is still held");
    assert!(removable(&w, item), "no link in this inventory");
    w.say("@getinvworn:blue=1002");
    w.world.rlva_pending();
    assert_eq!(w.world.inventory.queue, [(w.red, false)], "its unread folder is asked for");
}

/// The item reads asked for since the last call, sorted.
fn fetched(w: &mut Wardrobe) -> Vec<Uuid> {
    let mut items: Vec<_> = std::mem::take(&mut w.world.rlva.out)
        .into_iter()
        .filter_map(|c| match c {
            NetCommand::FetchItems { items, .. } => Some(items),
            _ => None,
        })
        .flatten()
        .collect();
    items.sort_unstable();
    items
}

/// What is not loaded under #RLV is still asked for at the next command,
/// once: an unread folder, a folder read again, the original of a link,
/// which is asked for three times in all, ten seconds apart.
#[test]
fn rlva_burst_asks_once_for_what_is_not_loaded() {
    let mut w = wardrobe();
    let ask = |w: &mut Wardrobe| {
        for _ in 0..5 {
            w.say("@getinv:green=1001");
            w.world.rlva_pending();
        }
        (std::mem::take(&mut w.world.inventory.queue), fetched(w))
    };
    // (what the demo asked for before)
    w.world.inventory.queue.clear();
    assert_eq!(ask(&mut w), (vec![], vec![]), "all is loaded");
    let (red, blue) = (w.red, w.blue);
    w.world.inventory.mark_unread([red]);
    assert_eq!(ask(&mut w), (vec![(red, false)], vec![]));
    w.world.inventory.mark_unread([red, blue]);
    let (mut folders, _) = ask(&mut w);
    folders.sort_unstable();
    assert_eq!(folders, [(red, false), (blue, false)], "each once more");
    let lost = [0xDEAD, 0xDEAE].map(Uuid::from_u128);
    w.world.inventory.server_updated(Vec::new(), vec![link(0xB020, w.rlv, lost[0])]);
    assert_eq!(ask(&mut w), (vec![], vec![lost[0]]));
    w.world.inventory.server_updated(Vec::new(), vec![link(0xB021, w.rlv, lost[1])]);
    assert_eq!(ask(&mut w), (vec![], vec![lost[1]]), "the new one only");
    let walked = walks(&w);
    let later = |w: &mut Wardrobe| {
        for (at, _) in w.world.rlva.inventory_fetches.values_mut() {
            *at = at.checked_sub(std::time::Duration::from_secs(10)).expect("a later time");
        }
    };
    for _ in 0..2 {
        later(&mut w);
        assert_eq!(ask(&mut w), (vec![], lost.to_vec()), "asked again");
    }
    later(&mut w);
    assert_eq!(ask(&mut w), (vec![], vec![]), "three times in all");
    assert_eq!(walks(&w), walked, "the inventory did not change");
    // RLVa switched off and on again starts over
    w.world.rlva_configure(false);
    w.world.rlva_configure(true);
    assert_eq!(ask(&mut w), (vec![], lost.to_vec()));
}

/// The locks noted for the objects of one attach request are those each of
/// them would get alone.
#[test]
fn rlva_burst_notes_each_object_of_a_request_with_the_locks_it_would_get_alone() {
    let mut w = wardrobe();
    w.say("@detachthis:red=n,addattach:stomach=n,attachthis:blue=n");
    w.world.inventory.add_items(vec![object(0xA020, w.blue), object(0xA021, w.clothes)]);
    let hat = Uuid::from_u128(0xA022);
    w.world.inventory.add_items(vec![object(0xA022, w.clothes)]);
    wear(&mut w.world, hat, 10);
    let items = [0xA020, 0xA021].map(Uuid::from_u128);
    for actor in [Uuid::nil(), w.hud] {
        let request = |item_id| aurora_net::AttachRequest {
            item_id,
            owner_id: Uuid::nil(),
            point: 0,
            add: false,
            flags: 0,
            group_mask: 0,
            everyone_mask: 0,
            next_owner_mask: 0,
            name: String::new(),
            desc: String::new(),
        };
        let command = NetCommand::RezAttachments(items.map(request).to_vec());
        w.world.rlva_note_attachment_command(&command, actor, Instant::now());
        for (item, blocked) in items.into_iter().zip([true, false]) {
            let points = w.world.avatar_lib.attach_points.keys().copied();
            let allowed: BTreeSet<u8> = points.filter(|p| w.world.rlva_can_add(item, *p, actor)).collect();
            let noted = &w.world.rlva.watchdog.wears[&item];
            assert_eq!(noted.allowed, allowed);
            assert_eq!(allowed.is_empty(), blocked, "a folder closed to wearing");
            assert!(!allowed.contains(&28));
            assert_eq!(noted.preserve, BTreeSet::from(w.red_items), "what cannot come off");
            assert_eq!(noted.previous.len(), 4);
        }
        assert!(w.world.rlva.watchdog.wears[&items[0]].seq < w.world.rlva.watchdog.wears[&items[1]].seq);
    }
}
