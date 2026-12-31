// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/lltexturectrl.cpp, newview/llviewerinventory.cpp
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! One asset id display rule for the Dev Toolbox and the explorers, in bulk:
//! the rule of `actions::asset_uuid_shown` (an inventory item holding the
//! asset with copy, modify and transfer, LLViewerInventoryItem::
//! getProtectedAssetUUID, indra/newview/llviewerinventory.cpp, and the UUID
//! field of LLFloaterTexturePicker, indra/newview/lltexturectrl.cpp), plus
//! the built-in assets, the local textures and demo mode. Any other id is
//! written `hidden-` and a short tag: the same asset keeps its tag for the
//! session, so a report still tells two textures apart, and the tag cannot
//! be turned back into the id.

use super::Inventory;
use super::actions::{FULL, held};
use std::collections::HashSet;
use std::hash::{BuildHasher, RandomState};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// How a hidden id starts in a text (`dev_toolbox::legend` reads it back).
pub const HIDDEN: &str = "hidden-";
/// Hex digits of the tag after [`HIDDEN`].
pub const TAG_LEN: usize = 8;

/// How long the windows that redraw every frame keep a set built for an
/// older inventory (`Inventory::recent_full_permission_assets`).
const RECENT: Duration = Duration::from_millis(500);

/// The full-permission assets of the inventory, built again when the
/// inventory changes.
#[derive(Default)]
pub(crate) struct Cache {
    snapshot: Mutex<Option<Snapshot>>,
}

struct Snapshot {
    key: (u64, usize),
    set: Arc<HashSet<Uuid>>,
    built: Instant,
}

impl Inventory {
    /// The assets an item of the inventory holds with full permissions:
    /// one scan per inventory change, then a lookup per id.
    pub fn full_permission_assets(&self) -> Arc<HashSet<Uuid>> {
        self.full_permission_assets_within(Duration::ZERO)
    }

    /// As [`Self::full_permission_assets`], for a window drawn every frame:
    /// while the inventory keeps changing (the load at login changes it
    /// almost every frame), the set is built again at most every
    /// [`RECENT`], so one such frame scans the inventory, not each.
    pub fn recent_full_permission_assets(&self) -> Arc<HashSet<Uuid>> {
        self.full_permission_assets_within(RECENT)
    }

    fn full_permission_assets_within(&self, age: Duration) -> Arc<HashSet<Uuid>> {
        let key = (self.generation, self.items.len());
        let mut cached = self.full_assets.snapshot.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(snapshot) = cached.as_ref()
            && (snapshot.key == key || snapshot.built.elapsed() < age)
        {
            return snapshot.set.clone();
        }
        let set: Arc<HashSet<Uuid>> = Arc::new(
            self.items
                .values()
                // the rights the agent holds, not the owner's mask: a Library
                // or someone else's item shows its id only when the agent
                // itself has full permissions, as actions::asset_uuid_shown and
                // LLViewerInventoryItem::getIsFullPerm (llviewerinventory.cpp)
                .filter(|it| held(self, it) & FULL == FULL && !it.asset_id.is_nil())
                .map(|it| it.asset_id)
                .collect(),
        );
        *cached = Some(Snapshot {
            key,
            set: set.clone(),
            built: Instant::now(),
        });
        set
    }
}

/// Ids every viewer knows: the null id, the built-in textures and blank
/// material, the glTF override's "removed" marker, the bake channels, the
/// collision sounds and the built-in animations (gUserAnimStates).
pub fn built_in(id: &Uuid) -> bool {
    use aurora_assets::material::OVERRIDE_NULL_UUID;
    use aurora_prim::te::{BLANK_NORMAL, BLANK_TEXTURE, DEFAULT_TEXTURE, TRANSPARENT_TEXTURE};
    id.is_nil()
        || [
            BLANK_TEXTURE,
            BLANK_NORMAL,
            DEFAULT_TEXTURE,
            TRANSPARENT_TEXTURE,
            crate::scene::meshes::BLANK_MATERIAL,
            OVERRIDE_NULL_UUID,
        ]
        .contains(id)
        || crate::scene::avatar::bake_slot_for(id).is_some()
        || crate::scene::sounds::is_collision(id)
        || crate::gestures::builtins::ANIMATIONS.iter().any(|(_, a)| a == id)
}

/// Demo mode (`AURORA_DEMO`, offline: no grid behind it).
fn demo_mode() -> bool {
    static DEMO: OnceLock<bool> = OnceLock::new();
    *DEMO.get_or_init(|| std::env::var_os("AURORA_DEMO").is_some())
}

/// The tag of a hidden id: a keyed hash whose key is drawn at each launch.
fn tag(id: &Uuid) -> u32 {
    static KEY: OnceLock<RandomState> = OnceLock::new();
    KEY.get_or_init(RandomState::new).hash_one(id) as u32
}

/// An asset id as a text writes it: in full, or hidden.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AssetId {
    Shown(Uuid),
    Hidden(u32),
}

impl std::fmt::Display for AssetId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AssetId::Shown(id) => write!(f, "{id}"),
            AssetId::Hidden(tag) => write!(f, "{HIDDEN}{tag:08x}"),
        }
    }
}

/// Like `Display`, so that `{:?}` of a list or an `Option` of them reads as
/// the ids would.
impl std::fmt::Debug for AssetId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(self, f)
    }
}

/// Which asset ids may be written out, taken once for a text or a frame.
#[derive(Clone)]
pub struct AssetIds {
    full: Arc<HashSet<Uuid>>,
    local: HashSet<Uuid>,
    every: bool,
    /// RLVa @viewtexture (RLV_BHVR_VIEWTEXTURE): built-in ids only.
    restricted: bool,
}

impl AssetIds {
    pub fn new(inv: &Inventory, local: impl IntoIterator<Item = Uuid>, demo: bool) -> Self {
        Self {
            full: inv.full_permission_assets(),
            local: local.into_iter().collect(),
            every: demo,
            restricted: false,
        }
    }

    /// The rule for the windows: the inventory, the local textures and demo
    /// mode of `world`.
    pub fn of(world: &crate::world::World) -> Self {
        Self::new(&world.inventory, world.local_assets.keys().copied(), demo_mode())
    }

    /// [`Self::of`] for a window that takes it every frame (the explorers,
    /// the blacklist, a tooltip): an inventory change shows within
    /// [`RECENT`] (`Inventory::recent_full_permission_assets`).
    pub fn per_frame(world: &crate::world::World) -> Self {
        Self {
            full: world.inventory.recent_full_permission_assets(),
            local: world.local_assets.keys().copied().collect(),
            every: demo_mode(),
            restricted: false,
        }
    }

    /// The rule for the Dev Toolbox's texts, which are mostly textures: as
    /// [`Self::of`], and built-in ids only while RLVa @viewtexture holds.
    pub fn diagnostics(world: &crate::world::World) -> Self {
        Self {
            restricted: !world.inventory.can_preview(0),
            ..Self::of(world)
        }
    }

    /// Whether `id` may be written out, copied or offered.
    pub fn shown(&self, id: &Uuid) -> bool {
        built_in(id) || self.every || (!self.restricted && (self.full.contains(id) || self.local.contains(id)))
    }

    /// `id` as a text writes it.
    pub fn id(&self, id: Uuid) -> AssetId {
        if self.shown(&id) {
            AssetId::Shown(id)
        } else {
            AssetId::Hidden(tag(&id))
        }
    }

    /// `text` with every id it writes in full (8-4-4-4-12 hexadecimal
    /// digits) passed through [`Self::id`]: for free text such as the log
    /// lines the Dev Toolbox copies, whose ids may be anything (an asset,
    /// an object, an agent). An id the rule does not show becomes its tag.
    pub fn hide_in(&self, text: &str) -> String {
        const LEN: usize = 36;
        let bytes = text.as_bytes();
        let hex = |i: usize| bytes.get(i).is_some_and(u8::is_ascii_hexdigit);
        let mut out = String::with_capacity(text.len());
        let mut start = 0;
        let mut i = 0;
        while i + LEN <= bytes.len() {
            let shaped = (i == 0 || !(hex(i - 1) || bytes[i - 1] == b'-'))
                && !(hex(i + LEN) || bytes.get(i + LEN) == Some(&b'-'))
                && (0..LEN).all(|k| {
                    if matches!(k, 8 | 13 | 18 | 23) {
                        bytes[i + k] == b'-'
                    } else {
                        hex(i + k)
                    }
                });
            if shaped && let Ok(id) = Uuid::parse_str(&text[i..i + LEN]) {
                out.push_str(&text[start..i]);
                out.push_str(&self.id(id).to_string());
                i += LEN;
                start = i;
            } else {
                i += 1;
            }
        }
        out.push_str(&text[start..]);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::inventory::actions::{COPY, MODIFY, TRANSFER};
    use aurora_net::inventory::InvItem;

    fn item(inv: &mut Inventory, n: u128, asset: Uuid, mask: u32) {
        inv.items.insert(
            Uuid::from_u128(n),
            InvItem {
                id: Uuid::from_u128(n),
                asset_id: asset,
                owner: inv.owner,
                owner_mask: mask,
                ..Default::default()
            },
        );
        inv.generation += 1;
    }

    /// An inventory of the agent's, which [`item`] fills with its items.
    fn owned() -> Inventory {
        Inventory {
            owner: Uuid::from_u128(0xa6),
            ..Default::default()
        }
    }

    #[test]
    fn an_asset_id_follows_the_agents_rights_not_the_owners_mask() {
        let agent = Uuid::from_u128(0xA);
        let mut inv = Inventory {
            owner: agent,
            ..Default::default()
        };
        let cases = [
            // (owner, group owned, owner mask, everyone mask, shown)
            ("own, full", agent, false, FULL, 0, true),
            ("own, no copy", agent, false, MODIFY | TRANSFER, 0, false),
            ("own, no transfer", agent, false, MODIFY | COPY, 0, false),
            ("own, no modify", agent, false, COPY | TRANSFER, 0, false),
            ("group owned", Uuid::from_u128(0x6), true, FULL, 0, false),
            ("group owned, full for everyone", Uuid::from_u128(0x6), true, FULL, FULL, true),
            ("someone else's", Uuid::from_u128(0xB), false, FULL, 0, false),
            ("Library", Uuid::from_u128(0x11B), false, FULL, COPY, false),
            ("Library, full for everyone", Uuid::from_u128(0x11B), false, FULL, FULL, true),
        ];
        for (n, (_, owner, group_owned, owner_mask, everyone_mask, _)) in cases.iter().enumerate() {
            inv.items.insert(
                Uuid::from_u128(n as u128 + 1),
                InvItem {
                    id: Uuid::from_u128(n as u128 + 1),
                    asset_id: Uuid::from_u128(0x100 + n as u128),
                    owner: *owner,
                    group_owned: *group_owned,
                    owner_mask: *owner_mask,
                    everyone_mask: *everyone_mask,
                    ..Default::default()
                },
            );
        }
        inv.generation += 1;
        let ids = AssetIds::new(&inv, std::iter::empty(), false);
        for (n, (case, .., shown)) in cases.iter().enumerate() {
            let asset = Uuid::from_u128(0x100 + n as u128);
            assert_eq!(ids.shown(&asset), *shown, "{case}");
            assert_eq!(
                ids.shown(&asset),
                actions_rule(&inv, asset),
                "{case}: the same as the picker's rule"
            );
        }
    }

    fn actions_rule(inv: &Inventory, asset: Uuid) -> bool {
        crate::world::inventory::actions::asset_uuid_shown(inv, asset)
    }

    #[test]
    fn an_asset_id_is_written_for_full_permissions_local_built_in_or_demo() {
        let mut inv = owned();
        let (asset, local) = (Uuid::from_u128(0x51), Uuid::from_u128(0x52));
        let ids = AssetIds::new(&inv, [local], false);
        assert!(!ids.shown(&asset), "not in the inventory");
        assert!(ids.shown(&local), "a local texture");
        assert!(ids.shown(&aurora_prim::te::BLANK_TEXTURE) && ids.shown(&Uuid::nil()));
        assert!(ids.shown(&crate::scene::avatar::BAKES[0].2), "a bake channel");
        assert!(AssetIds::new(&inv, [], true).shown(&asset), "demo mode");
        for missing in [COPY, MODIFY, TRANSFER] {
            item(&mut inv, 1, asset, FULL & !missing);
            assert!(!AssetIds::new(&inv, [], false).shown(&asset), "missing {missing:x}");
        }
        item(&mut inv, 2, asset, FULL);
        assert!(AssetIds::new(&inv, [], false).shown(&asset), "a second item with full permissions");
        // the same answer as the inventory windows' rule
        assert!(crate::world::inventory::actions::asset_uuid_shown(&inv, asset));
    }

    #[test]
    fn the_full_permission_assets_follow_the_inventory() {
        let mut inv = owned();
        let asset = Uuid::from_u128(0x61);
        item(&mut inv, 1, asset, FULL);
        let before = inv.full_permission_assets();
        assert!(Arc::ptr_eq(&before, &inv.full_permission_assets()), "built once per change");
        inv.items.remove(&Uuid::from_u128(1));
        inv.generation += 1;
        assert!(!inv.full_permission_assets().contains(&asset), "gone with its item");
    }

    #[test]
    fn a_window_drawn_every_frame_keeps_a_recent_set_while_the_inventory_changes() {
        let mut inv = owned();
        let asset = Uuid::from_u128(0x65);
        item(&mut inv, 1, asset, FULL);
        assert!(
            inv.recent_full_permission_assets().contains(&asset),
            "the first set is built at once"
        );
        inv.items.remove(&Uuid::from_u128(1));
        inv.generation += 1;
        assert!(
            inv.recent_full_permission_assets().contains(&asset),
            "built again after RECENT only"
        );
        assert!(
            !inv.full_permission_assets().contains(&asset),
            "a text takes the inventory as it is"
        );
        assert!(!inv.recent_full_permission_assets().contains(&asset), "and the windows follow it");
    }

    #[test]
    fn a_hidden_id_keeps_its_tag_and_leaves_nothing_of_the_id() {
        let inv = Inventory::default();
        let ids = AssetIds::new(&inv, std::iter::empty(), false);
        let (a, b) = (Uuid::from_u128(0x2bd25806_c894_2b00_807e_495a276ddcd5), Uuid::from_u128(0x71));
        let text = ids.id(a).to_string();
        assert!(text.starts_with(HIDDEN) && text.len() == HIDDEN.len() + TAG_LEN, "{text}");
        assert_eq!(text, ids.id(a).to_string(), "the same tag for the same asset");
        assert_ne!(text, ids.id(b).to_string());
        let hex = a.simple().to_string();
        assert!(!hex.contains(&text[HIDDEN.len()..]), "{text}");
        assert_eq!(format!("{:?}", [ids.id(a)]), format!("[{text}]"));
        assert_eq!(ids.id(Uuid::nil()).to_string(), Uuid::nil().to_string());
    }

    #[test]
    fn the_texture_view_restriction_leaves_built_in_ids_only() {
        let mut inv = owned();
        let asset = Uuid::from_u128(0x81);
        item(&mut inv, 1, asset, FULL);
        let ids = AssetIds {
            restricted: true,
            ..AssetIds::new(&inv, [Uuid::from_u128(0x82)], false)
        };
        assert!(!ids.shown(&asset) && !ids.shown(&Uuid::from_u128(0x82)));
        assert!(ids.shown(&aurora_prim::te::TRANSPARENT_TEXTURE));
    }

    /// Timings of the rule on a 50,000-item inventory, for the release
    /// build: `cargo test --release --workspace asset_id_rule_timings --
    /// --ignored --nocapture`.
    #[test]
    #[ignore = "timing, run by hand in release"]
    fn asset_id_rule_timings() {
        use std::hint::black_box;
        let mut inv = owned();
        for n in 0..50_000u128 {
            let mask = if n % 3 == 0 { FULL } else { COPY | TRANSFER };
            inv.items.insert(
                Uuid::from_u128(n + 1),
                InvItem {
                    id: Uuid::from_u128(n + 1),
                    asset_id: Uuid::from_u128(0x1_0000_0000 + n),
                    owner_mask: mask,
                    ..Default::default()
                },
            );
        }
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let mut rebuilds: Vec<_> = (0..50)
            .map(|_| {
                inv.generation += 1;
                let start = Instant::now();
                black_box(inv.full_permission_assets());
                start.elapsed()
            })
            .collect();
        rebuilds.sort();
        println!(
            "full_permission_assets rebuild, 50k items: median {:.3} ms, max {:.3} ms",
            ms(rebuilds[25]),
            ms(rebuilds[49])
        );
        // the load at login: the inventory changes every frame, a frame
        // every 1/120 s, for two seconds
        for (name, recent) in [("every frame", false), ("per_frame (RECENT)", true)] {
            let (mut total, mut max, mut over) = (Duration::ZERO, Duration::ZERO, 0);
            let frames = 240;
            for _ in 0..frames {
                inv.generation += 1;
                let start = Instant::now();
                black_box(if recent {
                    inv.recent_full_permission_assets()
                } else {
                    inv.full_permission_assets()
                });
                let took = start.elapsed();
                total += took;
                max = max.max(took);
                over += usize::from(took > Duration::from_micros(100));
                std::thread::sleep(Duration::from_micros(8333));
            }
            println!(
                "inventory changing each frame, {name}: mean {:.4} ms a frame, max {:.3} ms, {over} of {frames} frames over 0.1 ms",
                ms(total) / frames as f64,
                ms(max)
            );
        }
        let local: Vec<_> = (0..10u128).map(|n| Uuid::from_u128(0x2_0000_0000 + n)).collect();
        for (name, local) in [("no local texture", &local[..0]), ("10 local textures", &local[..])] {
            let calls = 10_000;
            let start = Instant::now();
            for _ in 0..calls {
                black_box(AssetIds::new(&inv, local.iter().copied(), false).shown(&Uuid::from_u128(0x1_0000_0003)));
            }
            println!(
                "AssetIds unchanged inventory, {name}: {:.4} ms a call",
                ms(start.elapsed()) / calls as f64
            );
        }
        let ids = AssetIds::new(&inv, std::iter::empty(), false);
        let calls = 100_000u128;
        let start = Instant::now();
        for n in 0..calls {
            black_box(ids.shown(&Uuid::from_u128(0x4_0000_0000 + n)));
        }
        println!(
            "shown, an id that is not built in: {:.5} ms a call",
            ms(start.elapsed()) / calls as f64
        );
        let start = Instant::now();
        for _ in 0..20 {
            black_box(crate::ui::inventory::thumbnail::image_source_allowed(
                &inv,
                &Uuid::from_u128(0x3_0000_0000),
                false,
                false,
            ));
        }
        println!(
            "item image source check, 50k items, id not found: {:.3} ms a call",
            ms(start.elapsed()) / 20.0
        );
    }

    #[test]
    fn free_text_keeps_only_the_ids_the_rule_shows() {
        let mut inv = owned();
        let full = Uuid::from_u128(0xF0);
        let theirs = Uuid::from_u128(0xB0);
        item(&mut inv, 1, full, FULL);
        item(&mut inv, 2, theirs, COPY);
        let ids = AssetIds::new(&inv, std::iter::empty(), false);
        let blank = aurora_prim::te::BLANK_TEXTURE;
        let line = format!("settings asset {theirs}: unreadable; texture {full}, blank {blank} — é");
        let hidden = ids.hide_in(&line);
        assert!(!hidden.contains(&theirs.to_string()), "{hidden}");
        assert!(
            hidden.contains(&ids.id(theirs).to_string()),
            "the same tag as the windows: {hidden}"
        );
        assert!(
            hidden.contains(&full.to_string()) && hidden.contains(&blank.to_string()),
            "{hidden}"
        );
        assert!(hidden.ends_with(" — é"));
        assert_eq!(
            ids.hide_in(&theirs.to_string().to_uppercase()),
            ids.id(theirs).to_string(),
            "any case"
        );
        // not an id: longer hexadecimal runs, a missing group, no ids at all
        for text in [
            format!("a{theirs}"),
            format!("{theirs}-0"),
            theirs.simple().to_string(),
            "no id here".to_owned(),
            String::new(),
        ] {
            assert_eq!(ids.hide_in(&text), text);
        }
    }
}
