//! How long a burst of RLVa commands takes (#7458), one command per message:
//! `cargo test --workspace rlva_burst_timing -- --ignored --nocapture --test-threads=1`
//! (the test profile does not optimise the viewer: set its `opt-level` to 3
//! in Cargo.toml for numbers near those of a release build). The checks of
//! such bursts are in `burst_tests.rs`.

use super::link_lock_tests::{folder, link, object, wear};
use crate::world::World;
use crate::world::appearance::{self, Action};
use aurora_net::{ChatMessage, ChatSourceType, ChatType, NetCommand, NetEvent, inventory::InvItem};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Links per outfit folder: 6 objects and 2 clothing layers.
const PER: u128 = 8;
const GROUPS: u128 = 20;
const OTHER_FOLDERS: u128 = 1500;
const ITEMS: u128 = 50_000;
const WORN: u128 = 36;
const BURSTS: [usize; 2] = [200, 700];
/// The folder locks held before the burst.
const HELD: [usize; 4] = [0, 3, 100, 400];
const POINTS: [&str; 10] = [
    "chest",
    "skull",
    "left shoulder",
    "right shoulder",
    "left hand",
    "right hand",
    "spine",
    "pelvis",
    "stomach",
    "neck",
];

/// A large inventory, a wardrobe of `outfits` folders of links under #RLV
/// and 36 worn objects, one of them the HUD that issues the commands.
struct Rig {
    world: World,
    issuer: Uuid,
    outfits: u128,
}

fn rig(outfits: u128) -> Rig {
    let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    for event in crate::demo::events() {
        world.apply(event);
    }
    world.rlva_configure(true);
    world.movement_complete = true;
    world.inventory.folders.clear();
    world.inventory.items.clear();
    let id = Uuid::from_u128;
    let root = folder(&mut world, 0xF000_0000, Uuid::nil(), "My Inventory", 8);
    world.inventory.root = root;
    let rlv = folder(&mut world, 0xF000_0001, root, "#RLV", -1);
    let cof = folder(&mut world, 0xF000_0002, root, "Current Outfit", 46);
    for f in 0..OTHER_FOLDERS {
        folder(&mut world, 0xF100_0000 + f, root, &format!("Folder {f}"), -1);
    }
    let mut items: Vec<InvItem> = (0..ITEMS)
        .map(|i| {
            let mut it = object(0xA000_0000 + i, id(0xF100_0000 + i % OTHER_FOLDERS));
            it.name = format!("Thing {i} ({})", POINTS[(i % 10) as usize]);
            if i % PER >= 6 {
                it.asset_type = 5;
                it.flags = 4 + (i / PER % 10) as u32;
            }
            it
        })
        .collect();
    for g in 0..GROUPS {
        folder(&mut world, 0xF200_0000 + g, rlv, &format!("wardrobe {g}"), -1);
    }
    for n in 0..outfits {
        let sub = folder(
            &mut world,
            0xF300_0000 + n,
            id(0xF200_0000 + n % GROUPS),
            &format!("outfit {n}"),
            -1,
        );
        items.extend((0..PER).map(|k| link(0xB000_0000 + n * PER + k, sub, id(0xA000_0000 + n * PER + k))));
    }
    let worn: Vec<u128> = (0..).filter(|i| i % PER < 6).take(WORN as usize - 1).collect();
    items.push(object(0xC000_0000, rlv));
    items.push(link(0xC100_0000, cof, id(0xC000_0000)));
    items.extend(worn.iter().map(|i| link(0xC200_0000 + i, cof, id(0xA000_0000 + i))));
    world.inventory.add_items(items);
    let issuer = wear(&mut world, id(0xC000_0000), 35);
    for i in &worn {
        wear(&mut world, id(0xA000_0000 + i), (i % 10) as u8 + 1);
    }
    assert_eq!(world.rlva_worn_attachment_points().len(), WORN as usize);
    assert!(appearance::complete(&world.inventory, cof));
    world.rlva_watchdog_tick(Instant::now());
    Rig { world, issuer, outfits }
}

/// One frame of `App::update_rlva` over the queue: the forces and queries
/// run, then the first batch is written and its attachments are asked for.
#[derive(Default)]
struct Frame {
    queue: Duration,
    outfit: Duration,
    requests: Duration,
    changes: usize,
}

impl Rig {
    fn path(&self, i: usize) -> String {
        let n = i as u128 % self.outfits;
        format!("wardrobe {}/outfit {n}", n % GROUPS)
    }

    /// `World::on_chat`, one OwnerSay per command.
    fn hear(&mut self, commands: &[String]) -> Duration {
        let chats: Vec<_> = commands
            .iter()
            .map(|command| ChatMessage {
                from_name: "Wardrobe HUD".to_owned(),
                source_id: self.issuer,
                owner_id: self.world.agent_id,
                source_type: ChatSourceType::Object,
                chat_type: ChatType::OwnerSay,
                region: None,
                position: glam::Vec3::ZERO,
                message: command.clone(),
            })
            .collect();
        let start = Instant::now();
        for chat in chats {
            self.world.apply(NetEvent::Chat(chat));
        }
        start.elapsed()
    }

    /// `n` folder locks, from the last outfit down: the forced wears name none
    /// of them.
    fn lock(&mut self, n: usize) {
        let locks: Vec<_> = (0..n)
            .map(|i| format!("@detachallthis:{}=n", self.path(self.outfits as usize - 1 - i)))
            .collect();
        self.hear(&locks);
        assert_eq!(self.world.rlva.restrictions().len(), n);
    }

    /// The simulator takes `item` off.
    fn lose(&mut self, item: Uuid) {
        let index = self.world.worn_attachment(&item).expect("worn");
        let key = self.world.objects.get(index).expect("worn").key;
        self.world.apply(NetEvent::ObjectsKilled {
            handle: key.region,
            local_ids: vec![key.local_id],
        });
    }

    fn frame(&mut self) -> Frame {
        let w = &mut self.world;
        let now = Instant::now();
        w.rlva_watchdog_tick(now);
        w.rlva_pending();
        let mut frame = Frame {
            queue: now.elapsed(),
            ..Default::default()
        };
        if w.rlva.appearance.is_empty() {
            return frame;
        }
        let (actor, action) = w.rlva.appearance.remove(0);
        let start = Instant::now();
        if w.rlva_force_settled(&action, now) {
            return frame;
        }
        let Action::Force { remove, wear } = &action else {
            unreachable!("only forced batches here")
        };
        frame.changes = remove.len() + wear.len();
        let worn = w.outfit_attachment_items();
        let off = remove.iter().filter(|id| worn.contains(id)).copied().collect();
        let on = appearance::attachments_for_action(&w.inventory, w.agent_id, &action);
        let (change, _) = appearance::plan(&w.inventory, action, &w.outfit_attachment_points()).expect("planned");
        let mut outfit = NetCommand::UpdateOutfit {
            request: Uuid::from_u128(1),
            change,
        };
        w.rlva_prepare_outfit(&mut outfit, actor);
        assert!(w.rlva_allows_command(&outfit, actor));
        w.rlva_send_boundary(&mut outfit, actor);
        w.rlva_note_sent(&mut outfit, actor, now);
        frame.outfit = start.elapsed();
        let start = Instant::now();
        for mut command in [NetCommand::DetachAttachments(off), NetCommand::RezAttachments(on)] {
            w.rlva_send_boundary(&mut command, actor);
            w.rlva_note_sent(&mut command, actor, now);
        }
        frame.requests = start.elapsed();
        frame
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// A burst of locks: heard, then the check of the frame; nothing is queued.
#[test]
#[ignore = "a measurement, not a check"]
fn rlva_burst_timing_locks() {
    for outfits in [500, 2000] {
        for n in BURSTS {
            let mut r = rig(outfits);
            let locks: Vec<_> = (0..n)
                .map(|i| format!("@{}:{}=n", ["detachallthis", "attachallthis"][i / 400], r.path(i)))
                .collect();
            let heard = r.hear(&locks) + r.frame().queue;
            assert_eq!(r.world.rlva.restrictions().len(), n);
            println!("{n:4} folder locks added, #RLV of {outfits:4} outfits: {:8.1} ms", ms(heard));
            let mut r = rig(outfits);
            r.lock(3);
            let toggles: Vec<_> = (0..n)
                .map(|i| format!("@detach:{}={}", POINTS[i / 2 % 10], if i % 2 == 0 { "n" } else { "y" }))
                .collect();
            let heard = r.hear(&toggles) + r.frame().queue;
            println!(
                "{n:4} point locks on and off, 3 folder locks held, {outfits:4} outfits: {:8.1} ms",
                ms(heard)
            );
            // a locked object went off and waits to be put back meanwhile
            let mut r = rig(outfits);
            r.hear(&["@detach:chest=n".to_owned()]);
            r.lose(Uuid::from_u128(0xA000_0000));
            let heard = r.hear(&locks) + r.frame().queue;
            assert!(!r.world.rlva.watchdog.pending.is_empty());
            println!(
                "{n:4} folder locks added, an object to put back, {outfits:4} outfits: {:8.1} ms",
                ms(heard)
            );
        }
    }
}

/// A burst of forced removals and wears: heard, then run in one frame.
#[test]
#[ignore = "a measurement, not a check"]
fn rlva_burst_timing_forces() {
    for held in HELD {
        for n in BURSTS {
            let mut r = rig(500);
            r.lock(held);
            // (on: the pieces of one outfit, 24 objects in 4 folders)
            let forces: Vec<_> = (0..n)
                .map(|i| match i % 2 {
                    0 => format!("@detachall:{}=force", r.path(i / 2 % 80)),
                    _ => format!("@attachallover:{}=force", r.path(80 + i / 2 % 4)),
                })
                .collect();
            let heard = r.hear(&forces);
            let f = r.frame();
            assert!(f.changes > 24 && r.world.rlva.pending.is_empty());
            println!(
                "{n:4} forces, {held:3} folder locks held: heard {:7.1} ms, run {:8.1}, outfit written {:7.1}, attachments asked {:7.1}",
                ms(heard),
                ms(f.queue),
                ms(f.outfit),
                ms(f.requests)
            );
        }
    }
}

/// A burst of `@getinvworn`: heard, then answered in one frame.
#[test]
#[ignore = "a measurement, not a check"]
fn rlva_burst_timing_queries() {
    for held in HELD {
        for n in BURSTS {
            let mut r = rig(500);
            r.lock(held);
            let asks: Vec<_> = (0..n).map(|i| format!("@getinvworn:{}=2222", r.path(i))).collect();
            let heard = r.hear(&asks);
            let f = r.frame();
            let replies = r.world.rlva.out.iter().filter(|c| matches!(c, NetCommand::ChatReply { .. }));
            assert_eq!(replies.count(), n);
            println!(
                "{n:4} queries, {held:3} folder locks held: heard {:7.1} ms, answered {:8.1}",
                ms(heard),
                ms(f.queue)
            );
        }
    }
}

/// A wardrobe change piece by piece: each one locks a folder, takes an
/// outfit off, puts one on, locks another folder and asks. The outfit writes are taken as
/// acknowledged at once: their round trips are not counted.
#[test]
#[ignore = "a measurement, not a check"]
fn rlva_burst_timing_mixed() {
    for n in BURSTS {
        let mut r = rig(500);
        let commands: Vec<_> = (0..n)
            .map(|i| {
                let piece = i / 5;
                match i % 5 {
                    0 => format!("@detachallthis:{}=n", r.path(piece + 100)),
                    1 => format!("@detachall:{}=force", r.path(piece % 5)),
                    2 => format!("@attachallover:{}=force", r.path(80 + piece % 4)),
                    3 => format!("@attachallthis:{}=n", r.path(piece + 300)),
                    _ => format!("@getinvworn:{}=2222", r.path(80 + piece % 4)),
                }
            })
            .collect();
        let heard = r.hear(&commands);
        let (mut total, mut longest, mut frames) = (Duration::ZERO, Duration::ZERO, 0);
        while !(r.world.rlva.pending.is_empty() && r.world.rlva.appearance.is_empty()) {
            let f = r.frame();
            let all = f.queue + f.outfit + f.requests;
            total += all;
            longest = longest.max(all);
            frames += 1;
            r.world.rlva.watchdog.expected_detach.clear();
        }
        println!(
            "{n:4} mixed commands: heard {:8.1} ms, run in {frames} frames {:8.1}, longest frame {:7.1}",
            ms(heard),
            ms(total),
            ms(longest)
        );
    }
}
