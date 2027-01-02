//! People › Near you in Aurora's look (AURORA_DEMO_PEOPLE=rows|crowd|sheet|
//! legacy, docs/TESTING.md): the residents of the People mock-up around the
//! start position, at its ranges and in its states. `rows`: the rich rows
//! grouped by range; `sheet`: the same with the sheet of a friend open (the
//! window grows for it); `crowd`: forty residents in the compact density;
//! `legacy`: the same residents in Firestorm's radar table; `hover` and
//! `crowd-hover`: a friend with every badge under the pointer.
//!
//! The residents behind us are drawn (typing, sitting, away and do not
//! disturb come from their animations, as on the grid); the farther ones
//! are coarse locations only. Our friends of the scenario are the wolf of
//! the plaza ("Orion le Grand" here) and the first friend of the demo list.
//!
//! The other tabs, with the mock-up's contents: `friends` (four friends,
//! two online, Nova's sheet open; `friends-symbols` with the sets of
//! `visuals`: their symbols after the names, #1104), `groups` (the demo's three groups, the
//! first one pinned and its sheet open, the market's chat blocked), `sets`
//! (Family, Clubbing and Shop, a nickname and a non-friend, a row under the
//! pointer), `recent` (four residents met lately) and `blocked` (a resident
//! blocked in full, one for voice and text, an object for its sounds;
//! `blocked-empty`: nobody blocked, the server's "emptymutelist" answer;
//! `blocked-parts`: one more resident, blocked in part on this PC only;
//! with AURORA_BLOCK_NOTES=1 their notes and dates, and `blocked-why` the
//! "Why?" dialog of a block just made, `blocked-legacy` the same tab in the
//! Legacy layout). `friends-legacy` and `sets-legacy`: the Friends and Contact
//! sets tabs in Firestorm's look.

use super::{DEMO_LOUP, HANDLE, IDLE_ANIM, floor_at, prim, shape, te};
use crate::world::radar::{ANIM_AGENT_SIT_GROUND, ANIM_AGENT_TYPE};
use crate::world::status::{ANIM_AWAY, ANIM_DO_NOT_DISTURB};
use aurora_net::NetEvent;
use aurora_prim::ExtraParams;
use aurora_prim::params::*;
use glam::{Quat, Vec2, Vec3};
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Rows,
    /// `rows`, the wolf under the pointer with every badge.
    Hover,
    Crowd,
    /// `crowd`, Aria under the pointer with every badge.
    CrowdHover,
    Sheet,
    Legacy,
    Friends,
    Groups,
    Sets,
    Recent,
    Blocked,
}

pub fn mode() -> Option<Mode> {
    static MODE: std::sync::OnceLock<Option<Mode>> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| {
        let value = std::env::var("AURORA_DEMO_PEOPLE").ok()?;
        match value.split(':').next()?.trim() {
            "hover" => Some(Mode::Hover),
            "crowd" | "foule" => Some(Mode::Crowd),
            "crowd-hover" => Some(Mode::CrowdHover),
            "sheet" | "fiche" => Some(Mode::Sheet),
            "legacy" => Some(Mode::Legacy),
            "friends" | "amis" | "friends-symbols" | "friends-legacy" => Some(Mode::Friends),
            "groups" | "groupes" | "groups-hover" | "groups-hover-active" => Some(Mode::Groups),
            "sets" | "sets-import" | "cercles" | "visuals" | "visuals-stack" | "visuals-legacy" => Some(Mode::Sets),
            "recent" | "récent" | "recent-save" | "recent-restore" => Some(Mode::Recent),
            "blocked" | "bloqué" | "blocked-empty" | "blocked-parts" | "blocked-why" | "blocked-legacy" => Some(Mode::Blocked),
            name if name.starts_with("sets-") => Some(Mode::Sets),
            _ => Some(Mode::Rows),
        }
    })
}

/// What a `sets-…` scenario opens over People's contact sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetsScene {
    /// The Family set's editor at a tab, its badges unfolded, scrolled to
    /// its marker.
    Editor {
        tab: crate::ui::contacts::EditorTab,
        badges: bool,
        marker: bool,
    },
    /// The Family set's editor in a thin window: its preview on top.
    ThinEditor,
    QuickSort,
    Options,
    /// Two members chosen: the selection's bar.
    Select,
}

pub fn sets_scene() -> Option<SetsScene> {
    use crate::ui::contacts::EditorTab;
    let value = std::env::var("AURORA_DEMO_PEOPLE").ok()?;
    let editor = |tab, badges| {
        Some(SetsScene::Editor {
            tab,
            badges,
            marker: false,
        })
    };
    match value.split(':').next()?.trim() {
        "sets-editor" => editor(EditorTab::Look, false),
        "sets-editor-badges" => editor(EditorTab::Look, true),
        "sets-editor-marker" => Some(SetsScene::Editor {
            tab: EditorTab::Look,
            badges: false,
            marker: true,
        }),
        "sets-editor-thin" => Some(SetsScene::ThinEditor),
        "sets-editor-behaviour" => editor(EditorTab::Behaviour, false),
        "sets-editor-replies" => editor(EditorTab::Replies, false),
        "sets-editor-members" => editor(EditorTab::Members, false),
        "sets-sort" => Some(SetsScene::QuickSort),
        "sets-options" => Some(SetsScene::Options),
        "sets-select" => Some(SetsScene::Select),
        _ => None,
    }
}

/// Offline persistence across separate processes, using only the demo account.
pub fn persistence() -> Option<bool> {
    static MODE: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("AURORA_DEMO_PEOPLE").as_deref() {
        Ok("recent-save") => Some(true),
        Ok("recent-restore") => Some(false),
        _ => None,
    })
}

/// An explicit list width for offline responsive-layout checks.
fn width_override() -> Option<f32> {
    let value = std::env::var("AURORA_DEMO_PEOPLE").ok()?;
    let width: f32 = value.split_once(':')?.1.trim().parse().ok()?;
    (width.is_finite() && width >= 220.0).then_some(width)
}

/// The modes of the tabs after Near you.
fn contacts_mode() -> bool {
    matches!(
        mode(),
        Some(Mode::Friends | Mode::Groups | Mode::Sets | Mode::Recent | Mode::Blocked)
    )
}

/// The tab People opens on (ui::people::TAB_*).
pub fn tab() -> u8 {
    use crate::ui::people::{TAB_BLOCKED, TAB_FRIENDS, TAB_GROUPS, TAB_NEARBY, TAB_RECENT, TAB_SETS};
    match mode() {
        Some(Mode::Friends) => TAB_FRIENDS,
        Some(Mode::Groups) => TAB_GROUPS,
        Some(Mode::Sets) => TAB_SETS,
        Some(Mode::Recent) => TAB_RECENT,
        Some(Mode::Blocked) => TAB_BLOCKED,
        _ => TAB_NEARBY,
    }
}

/// The window's size in the mock-up, when it is not the default one.
pub fn window_size() -> Option<(f32, f32)> {
    if let Some(width) = width_override() {
        return Some((width, 600.0));
    }
    if legacy_tab() {
        return Some(crate::ui::people::DEFAULT_SIZE.into());
    }
    match mode()? {
        Mode::Sheet | Mode::Friends => Some((860.0, 600.0)),
        Mode::Groups => Some((860.0, 500.0)),
        Mode::Sets => Some((560.0, 640.0)),
        Mode::Recent | Mode::Blocked => Some((420.0, 300.0)),
        _ => None,
    }
}

/// A resident of the demo's buddy list (`demo::u`).
const fn buddy(n: u128) -> Uuid {
    Uuid::from_u128(super::DEMO_FRIEND.as_u128() - 100 + n)
}

/// The mock-up's non-friend of the family set, and the blocked residents.
pub const ORION_EXAMPLE: Uuid = buddy(102);
pub const ZED: Uuid = id(30);
const KAEL: Uuid = id(31);
const NOISY_SELLER: Uuid = id(32);
const LYRA: Uuid = id(33);

/// The names of the tabs' residents who are not around: (first, last,
/// chosen display name).
fn contacts_name(agent: &Uuid) -> Option<(&'static str, &'static str, &'static str)> {
    if !contacts_mode() {
        return None;
    }
    let example = aurora_i18n::tr!("demo-example");
    Some(match *agent {
        a if a == buddy(101) => ("pixelboutique", "Resident", ""),
        a if a == ORION_EXAMPLE => ("Orion", example, ""),
        a if a == buddy(103) => ("testtouch", "Resident", ""),
        _ => return None,
    })
}

/// The buddies of the demo's list the tabs leave out: they have their own.
pub fn hides_buddy(id: &Uuid) -> bool {
    contacts_mode() && *id == ORION_EXAMPLE
}

/// AURORA_DEMO_PEOPLE=blocked-empty: the Blocked tab, the server answering
/// the request with "emptymutelist" (a resident who blocks nobody).
pub fn server_empty_mute_list() -> bool {
    std::env::var("AURORA_DEMO_PEOPLE").is_ok_and(|value| value.split(':').next().is_some_and(|mode| mode.trim() == "blocked-empty"))
}

/// AURORA_DEMO_PEOPLE=blocked-parts: a resident the block list does not
/// have, whose worn and gesture sounds are blocked on this PC only
/// (`world::partial_blocks`), and the name they are listed under.
pub fn local_blocks() -> Option<(Uuid, String, u8)> {
    use crate::world::partial_blocks::{SOUND_GESTURE, SOUND_WORN};
    if mode() != Some(Mode::Blocked) {
        return None;
    }
    std::env::var("AURORA_DEMO_PEOPLE")
        .is_ok_and(|value| value.split(':').next().is_some_and(|mode| mode.trim() == "blocked-parts"))
        .then(|| {
            (
                LYRA,
                format!("Lyra {}", aurora_i18n::tr!("demo-example")),
                SOUND_WORN | SOUND_GESTURE,
            )
        })
}

/// AURORA_DEMO_PEOPLE=blocked|groups: the block list (a set flag means "not
/// blocked", LLMute flags); `groups`: the market's chat only.
pub fn mute_list() -> Option<String> {
    use crate::world::mutes::flag;
    match mode()? {
        Mode::Blocked => Some(format!(
            "1 {ZED} Zed {}|0\n1 {KAEL} Kael {}|{}\n2 {NOISY_SELLER} {}|{}\n",
            aurora_i18n::tr!("demo-spammer"),
            aurora_i18n::tr!("demo-shadow"),
            flag::PARTICLES | flag::OBJECT_SOUNDS,
            aurora_i18n::tr!("demo-noisy-seller"),
            flag::TEXT_CHAT | flag::VOICE_CHAT | flag::PARTICLES,
        )),
        Mode::Groups => Some(format!("0 {} Group:{}|\n", Uuid::nil(), super::DEMO_GROUP3)),
        _ if contacts_mode() => Some(String::new()),
        _ => None,
    }
}

/// The account's group limit for the groups tab's count.
pub fn group_limit() -> Option<i32> {
    contacts_mode().then_some(42)
}

/// The mock-up's contact sets, nickname, pinned group and recent people,
/// set for the run (nothing is written to the account's files), once the
/// buddy list is in.
pub fn seed(world: &mut crate::world::World) {
    if !contacts_mode() {
        return;
    }
    let mut sets = crate::world::contact_sets::ContactSets::default();
    // the default colour of a real account's store, so that a set made in
    // the demo looks as it would on the grid
    sets.set_default_color(crate::world::contact_sets::GREY);
    let friends: Vec<Uuid> = world.social.friends.iter().map(|f| f.id).collect();
    let is_friend = |id: &Uuid| friends.contains(id);
    for (name, color, members) in [
        (
            aurora_i18n::tr!("demo-family"),
            [0.957, 0.447, 0.714, 1.0],
            vec![DEMO_LOUP, NOVA, ORION_EXAMPLE],
        ),
        (
            "Clubbing",
            [0.369, 0.918, 0.831, 1.0],
            vec![id(1), id(2), id(5), id(6), id(7), id(8), id(9), id(10)],
        ),
        (
            aurora_i18n::tr!("demo-shop"),
            [0.988, 0.827, 0.302, 1.0],
            vec![id(3), id(11), id(12), id(13), id(14)],
        ),
    ] {
        sets.add_set(name);
        sets.set_color(name, color);
        sets.add_to_set(&members, name, is_friend);
    }
    // the contact sets tab: the wolf's display name is his nickname; each
    // set its badge and look, so that their tiles show the four cases (the
    // Legacy look's friends list too: its names take the sets' colours)
    if mode() == Some(Mode::Sets) || legacy_tab() {
        use crate::world::contact_sets::{MarkerScope, Visuals};
        sets.set_pseudonym(&[DEMO_LOUP], aurora_i18n::tr!("demo-orion-the-great"), is_friend);
        if !visuals() {
            for (name, icon, border, background, marker) in [
                (aurora_i18n::tr!("demo-family"), 0, true, true, MarkerScope::Region),
                ("Clubbing", 10, false, true, MarkerScope::Off),
                (aurora_i18n::tr!("demo-shop"), 7, true, false, MarkerScope::Off),
            ] {
                sets.set_visuals(
                    name,
                    Visuals {
                        icon: Some(icon),
                        border,
                        background,
                        nameplate_name: true,
                        ui_name: true,
                        chat_name: true,
                        minimap: true,
                        marker,
                        ..Default::default()
                    },
                );
            }
            // Nova in two sets: her chips
            sets.add_to_set(&[NOVA], "Clubbing", is_friend);
            sets.move_priority_to(aurora_i18n::tr!("demo-family"), 0);
        }
    }
    if visuals() {
        use crate::world::contact_sets::{PlateSize, Visuals};
        let family = aurora_i18n::tr!("demo-family");
        let shop = aurora_i18n::tr!("demo-shop");
        sets.add_to_set(&[DEMO_LOUP, NOVA, id(3)], family, is_friend);
        sets.add_to_set(&[DEMO_LOUP, NOVA], shop, is_friend);
        sets.set_visuals(
            family,
            Visuals {
                border: true,
                background: true,
                nameplate_name: true,
                ui_name: true,
                chat_name: true,
                chat_text: true,
                minimap: true,
                icon: Some(0),
                size: PlateSize::Reduced,
                marker: crate::world::contact_sets::MarkerScope::Region,
                marker_fade: Some(10),
                ..Default::default()
            },
        );
        sets.set_visuals(
            shop,
            Visuals {
                border: true,
                icon: Some(1),
                replace_friend: true,
                ..Default::default()
            },
        );
        sets.move_priority(shop, true);
        sets.set_stack_icons(std::env::var("AURORA_DEMO_PEOPLE").is_ok_and(|v| v == "visuals-stack"));
    }
    if std::env::var("AURORA_DEMO_PEOPLE").is_ok_and(|v| v.split(':').next() == Some("sets-import")) {
        // Synthetic complete account export: an existing set and a new one,
        // including a resident outside the buddy list. Use the real parser
        // and merger, retaining the demo's in-memory-only storage.
        let mut full = aurora_llsd::Llsd::new_map();
        let mut set = aurora_llsd::Llsd::new_map();
        let mut members = aurora_llsd::Llsd::new_map();
        members.insert(DEMO_LOUP.to_string(), "");
        members.insert(id(11).to_string(), "");
        set.insert("friends", members);
        let mut color = aurora_llsd::Llsd::new_array();
        for component in [0.369, 0.918, 0.831, 1.0] {
            color.push(component);
        }
        set.insert("color", color);
        full.insert(aurora_i18n::tr!("demo-family"), set.clone());
        full.insert("Networking", set);
        match crate::world::contact_sets::importing::ImportData::from_xml(&aurora_llsd::to_xml(&full)) {
            Ok(data) => {
                if let Err(e) = sets.merge_import(data, is_friend) {
                    log::warn!("demo contact import failed: {e}");
                }
            }
            Err(e) => log::warn!("demo contact import invalid: {e}"),
        }
    }
    world.contact_sets = sets;
    if mode() == Some(Mode::Blocked) {
        seed_block_notes(world);
    }
    world.groups.favorites.insert(super::DEMO_GROUP1);
    // "2 notices" on the first group
    world.group_data.set_read(super::DEMO_GROUP1, super::group::read_but_two());
    if persistence() == Some(false) {
        return;
    }
    if persistence() == Some(true) {
        world.social.session_mut(NOVA);
    }
    let now = std::time::SystemTime::now();
    let here = world.region_name();
    for (who, minutes, region) in [
        (id(8), if mode() == Some(Mode::Recent) { 2_332 * 60 } else { 120 }, here.as_str()),
        (buddy(101), 64, aurora_i18n::tr!("demo-boreal-lagoon")),
        (id(1), 12, here.as_str()),
        (NOVA, 3, here.as_str()),
    ] {
        let when = now - std::time::Duration::from_secs(minutes * 60);
        world.recent.add(world.agent_id, who, false, region, when);
    }
}

/// The block notes of the Blocked tab, for the run (never written): Zed
/// blocked as spam with details, Kael found already blocked, the seller
/// blocked as a noisy object; `blocked-why` asks why Zed was blocked.
fn seed_block_notes(world: &mut crate::world::World) {
    use crate::world::block_notes::{Key, Note, Prompt, Reason};
    let note = |date, first_seen, reason, text: &str| Note {
        date,
        first_seen,
        reason,
        text: text.to_owned(),
    };
    world.block_notes.seed(
        world.agent_id,
        vec![
            (
                Key::Id(ZED),
                note(1_795_878_000, false, Some(Reason::Spam), aurora_i18n::tr!("demo-block-note-zed")),
            ),
            (Key::Id(KAEL), note(1_791_126_000, true, None, "")),
            (Key::Id(NOISY_SELLER), note(1_796_828_400, false, Some(Reason::Noisy), "")),
        ],
    );
    let why = std::env::var("AURORA_DEMO_PEOPLE").is_ok_and(|v| v.split(':').next().is_some_and(|m| m.trim() == "blocked-why"));
    if why {
        world.block_notes.prompt = Some(Prompt {
            key: Key::Id(ZED),
            name: format!("Zed {}", aurora_i18n::tr!("demo-spammer")),
            object: false,
        });
    }
}

pub fn visuals() -> bool {
    static MODE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| std::env::var("AURORA_DEMO_PEOPLE").is_ok_and(|v| v.starts_with("visuals") || v.starts_with("friends-symbols")))
}

/// The crowd's density: `crowd` and `crowd-hover`.
pub fn compact() -> bool {
    matches!(mode(), Some(Mode::Crowd | Mode::CrowdHover))
}

/// Every badge a friend can carry: voice, typing, sitting, payment info,
/// note (and the friend's heart).
fn every_badge(state: &mut State) {
    state.voice = Some(true);
    state.typing = true;
    state.sitting = true;
    state.pays = true;
    state.note = true;
}

/// `friends-legacy` and `sets-legacy`: these tabs in Firestorm's look.
fn legacy_tab() -> bool {
    static TAB: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TAB.get_or_init(|| {
        std::env::var("AURORA_DEMO_PEOPLE")
            .is_ok_and(|v| matches!(v.split(':').next().map(str::trim), Some("friends-legacy" | "sets-legacy")))
    })
}

/// `legacy`, `friends-legacy`, `sets-legacy`: Firestorm's look for this run,
/// whatever the preference says.
pub fn legacy() -> bool {
    // AURORA_DEMO_RADAR_MARKS=legacy shows its marks in the same table
    legacy_tab() || mode() == Some(Mode::Legacy) || blocked_legacy() || crate::ui::avatar_marks::demo_legacy()
}

/// `blocked-legacy`: the Blocked tab of the Legacy layout, with its notes.
fn blocked_legacy() -> bool {
    std::env::var("AURORA_DEMO_PEOPLE").is_ok_and(|v| v.split(':').next().map(str::trim) == Some("blocked-legacy"))
}

/// The first friend of the demo buddy list (a display name "Nova ♪").
pub const NOVA: Uuid = super::DEMO_FRIEND;

const fn id(n: u128) -> Uuid {
    Uuid::from_u128(0xA0E0_9E09_0000_0000_0000_0000_0000_0000 | n)
}

#[derive(Clone, Copy, Default)]
struct State {
    away: bool,
    busy: bool,
    typing: bool,
    sitting: bool,
    /// In the voice channel: speaking (true) or silent.
    voice: Option<bool>,
    /// Payment info on file.
    pays: bool,
    /// We wrote a note on their profile.
    note: bool,
}

struct Resident {
    id: Uuid,
    first: &'static str,
    last: &'static str,
    /// Chosen display name; empty for none.
    display: &'static str,
    /// Meters from us on the ground; None for a coarse location without
    /// altitude.
    range: Option<f32>,
    /// Drawn (exact place, animations) or a coarse location only.
    drawn: bool,
    /// Minutes since the arrival.
    minutes: f64,
    state: State,
    /// Gradient of the profile picture.
    picture: Option<u8>,
}

/// The mock-up's list: three whispers, two more within the chat, the shouts,
/// then the far ones.
fn rich() -> Vec<Resident> {
    let example = aurora_i18n::tr!("demo-example");
    let s = |f: fn(&mut State)| {
        let mut st = State::default();
        f(&mut st);
        st
    };
    let r = |id, first, last, display, range: f32, minutes, state, picture| Resident {
        id,
        first,
        last,
        display,
        range: Some(range),
        drawn: true,
        minutes,
        state,
        picture,
    };
    let far = |n, first, range: Option<f32>, minutes| Resident {
        id: id(n),
        first,
        last: example,
        display: "",
        range,
        drawn: false,
        minutes,
        state: State::default(),
        picture: Some((n % 4) as u8),
    };
    vec![
        // the wolf of the plaza stands there already, 4.7 m away
        r(
            DEMO_LOUP,
            "Orion",
            example,
            aurora_i18n::tr!("demo-orion-the-great"),
            4.7,
            2.0,
            s(|s| {
                s.busy = true;
                s.voice = Some(true);
                s.pays = true;
            }),
            Some(1),
        ),
        r(
            id(1),
            "Lune",
            example,
            "",
            6.9,
            5.0,
            s(|s| {
                s.typing = true;
                s.pays = true;
            }),
            Some(2),
        ),
        r(
            id(2),
            "tesstouch",
            "Resident",
            "Tess ✧",
            8.1,
            8.0,
            s(|s| {
                s.voice = Some(true);
                s.note = true;
            }),
            Some(0),
        ),
        r(
            id(3),
            "Brume",
            example,
            "La Brume",
            8.0,
            11.0,
            s(|s| {
                s.away = true;
                s.pays = true;
            }),
            Some(0),
        ),
        r(NOVA, "Nova", example, "Nova ♪", 9.8, 14.0, s(|s| s.voice = Some(true)), Some(3)),
        r(
            id(5),
            "Maxi",
            "Ville",
            "Maximilienne ♪",
            17.6,
            17.0,
            s(|s| {
                s.sitting = true;
                s.pays = true;
            }),
            Some(2),
        ),
        r(id(6), "Iris", example, "", 24.6, 20.0, s(|s| s.typing = true), Some(2)),
        r(id(7), "Sol", example, "Sol ♪", 25.5, 23.0, s(|s| s.voice = Some(true)), Some(0)),
        r(
            id(8),
            "Atlas",
            example,
            "",
            42.0,
            26.0,
            s(|s| {
                s.away = true;
                s.sitting = true;
            }),
            Some(1),
        ),
        far(9, "Vega", Some(63.0), 31.0),
        far(10, "Kiri", Some(88.0), 35.0),
        far(11, "Oda", Some(96.0), 41.0),
        far(12, "Pax", Some(153.4), 47.0),
        far(13, "Rhea", Some(116.0), 52.0),
        far(14, "Zed", Some(119.0), 58.0),
        far(15, "Wren", None, 64.0),
    ]
}

/// The mock-up's crowd: forty names, ranges growing slowly then faster.
fn crowd() -> Vec<Resident> {
    const FIRST: [&str; 40] = [
        "Aria", "Bram", "Cléo", "Dax", "Elin", "Faro", "Gaïa", "Hugo", "Ines", "Jun", "Kiri", "Lior", "Mira", "Nils", "Oda", "Pax",
        "Quinn", "Rhea", "Sven", "Tali", "Ugo", "Vela", "Wren", "Xan", "Yuna", "Zed", "Ama", "Bix", "Coral", "Dune", "Eko", "Fen", "Gil",
        "Hale", "Isa", "Jax", "Koa", "Luz", "Moss", "Nyx",
    ];
    let last = [aurora_i18n::tr!("demo-example"), "Démo", "Lumen", "Brisé", "Nord"];
    FIRST
        .iter()
        .enumerate()
        .map(|(i, first)| {
            let k = i % 10;
            let state = State {
                away: i % 8 == 3,
                busy: i % 8 == 5,
                typing: k == 2 || k == 9,
                sitting: k == 6,
                voice: (k == 0 || k == 5 || k == 9).then_some(true),
                pays: k == 3 || k == 7,
                note: k == 7,
            };
            let i = i as f32;
            Resident {
                id: id(100 + i as u128),
                first,
                last: last[i as usize % last.len()],
                display: "",
                range: Some(2.0 + i * i * 0.055 + i * 1.3),
                drawn: true,
                minutes: f64::from(1.0 + i * 1.5),
                state,
                picture: Some((i as usize % 4) as u8),
            }
        })
        .collect()
}

/// The residents of the scenario (asked every frame by the voice levels).
fn residents() -> &'static [Resident] {
    static RESIDENTS: std::sync::OnceLock<Vec<Resident>> = std::sync::OnceLock::new();
    RESIDENTS.get_or_init(|| {
        let mut list = match mode() {
            None => Vec::new(),
            Some(_) if compact() => crowd(),
            Some(_) => rich(),
        };
        // the row under the pointer carries every badge
        if let Some(r) = hovered()
            .filter(|_| matches!(mode(), Some(Mode::Hover | Mode::CrowdHover)))
            .and_then(|h| list.iter_mut().find(|r| r.id == h))
        {
            every_badge(&mut r.state);
        }
        list
    })
}

/// Our friends in the scenario: (id, rights we grant, rights we have).
pub fn friends() -> Vec<(Uuid, i32, i32)> {
    match mode() {
        None => Vec::new(),
        Some(_) if compact() => [100, 110, 120].into_iter().map(|n| (id(n), 3, 1)).collect(),
        // the friends tab's four: pixelboutique sees us online, testtouch
        // nothing
        Some(_) if contacts_mode() => vec![(NOVA, 3, 7), (DEMO_LOUP, 7, 3), (buddy(101), 1, 1), (buddy(103), 0, 1)],
        // Nova: online status and map granted, her map and objects received
        Some(_) => vec![(NOVA, 3, 7), (DEMO_LOUP, 7, 3)],
    }
}

/// Our friends online: Nova and the wolf in the tabs' modes.
fn online_friends() -> Vec<Uuid> {
    if contacts_mode() {
        vec![NOVA, DEMO_LOUP]
    } else {
        friends().into_iter().map(|(id, _, _)| id).collect()
    }
}

/// The resident whose sheet opens with `sheet` and `friends`.
pub fn sheet() -> Option<Uuid> {
    if mode() == Some(Mode::Friends) && width_override().is_some() {
        return None;
    }
    matches!(mode(), Some(Mode::Sheet | Mode::Friends)).then_some(NOVA)
}

/// The row shown selected and under the pointer with `rows`, as in the
/// mock-up: Tess.
pub fn hovered() -> Option<Uuid> {
    match mode()? {
        Mode::Rows => Some(id(2)),
        Mode::Hover => Some(DEMO_LOUP),
        Mode::CrowdHover => Some(id(100)),
        Mode::Sets => Some(NOVA),
        Mode::Blocked => Some(ZED),
        Mode::Groups => groups_hover(),
        _ => None,
    }
}

/// `groups-hover`: the Northern Wolves under the pointer, its Activate out;
/// `groups-hover-active`: the active Aurora Builders, its Deactivate.
fn groups_hover() -> Option<Uuid> {
    match std::env::var("AURORA_DEMO_PEOPLE").ok()?.split(':').next()?.trim() {
        "groups-hover" => Some(super::DEMO_GROUP2),
        "groups-hover-active" => Some(super::DEMO_GROUP1),
        _ => None,
    }
}

/// Names of the scenario's residents: (first, last, chosen display name).
pub fn name(agent: &Uuid) -> Option<(&'static str, &'static str, &'static str)> {
    if let Some(n) = contacts_name(agent) {
        return Some(n);
    }
    let r = residents().iter().find(|r| r.id == *agent)?;
    Some((r.first, r.last, r.display))
}

/// Minutes since each resident arrived, for the radar's first sightings.
pub fn arrivals() -> Vec<(Uuid, f64)> {
    residents().iter().map(|r| (r.id, r.minutes * 60.0)).collect()
}

/// Their profile: payment info, a young account, a note, a picture.
pub fn profile(p: &mut aurora_net::AvatarProfile) {
    use aurora_net::profile::flags;
    let Some(r) = residents().iter().find(|r| r.id == p.id) else {
        return;
    };
    p.flags = if r.state.pays { flags::IDENTIFIED } else { 0 };
    p.notes = Some(if r.state.note {
        aurora_i18n::tr!("demo-met-at-the-beach-very-friendly").to_owned()
    } else {
        String::new()
    });
    if r.first == "tesstouch" {
        // three days old: the age alert's red in the sheet
        let today = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64());
        p.born = Some(today - 3.5 * 86_400.0);
    }
    p.hide_age = Some(false);
    if let Some(gradient) = r.picture {
        p.sl_image = super::tags::picture_texture(gradient);
    }
}

/// Who is in the voice channel, and who speaks: (raw level, speaking).
pub fn voice(levels: &mut HashMap<Uuid, (f32, bool)>, time: f64) {
    for r in residents() {
        if let Some(speaking) = r.state.voice {
            // silent in the channel, or talking in short bursts
            let level = if speaking {
                0.4 + 0.2 * (time * 3.0).sin().abs() as f32
            } else {
                0.0
            };
            levels.insert(r.id, (level, speaking));
        }
    }
}

/// Where we stand (demo::events), and the way the residents are laid out:
/// behind us, so that their name plates stay out of the view.
const START: Vec2 = Vec2::new(132.0, 126.0);

/// The local id of the wolf of the plaza (demo::events: 9000 is ours).
const WOLF_LOCAL_ID: u32 = 9001;

/// Where an avatar's center stands above the ground.
const BODY: f32 = 0.84;

/// A place `range` meters from us (in space, the ground's slope counted)
/// inside the region, behind us: the k-th resident a little apart from the
/// previous one.
fn place(k: usize, range: f32) -> Vec3 {
    let me = START.extend(floor_at(START.x, START.y) + BODY);
    let mut angle = std::f32::consts::PI + 0.46 + ((k % 9) as f32 - 4.0) * 0.32;
    for _ in 0..24 {
        // the height between us takes its share of the range
        let mut ground = range;
        let mut at = START + Vec2::from_angle(angle) * ground;
        for _ in 0..3 {
            let dz = floor_at(at.x, at.y) + BODY - me.z;
            ground = (range * range - dz * dz).max(0.0).sqrt();
            at = START + Vec2::from_angle(angle) * ground;
        }
        if (4.0..252.0).contains(&at.x) && (4.0..252.0).contains(&at.y) {
            return at.extend(floor_at(at.x, at.y) + BODY);
        }
        angle += 0.3;
    }
    me
}

/// The k-th resident's avatar object, standing at `pos`.
fn avatar(k: usize, r: &Resident, pos: Vec3) -> aurora_net::objects::ObjectUpdate {
    let boxp = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let mut a = prim(
        120_000 + k as u32,
        pos,
        Quat::from_rotation_z(k as f32 * 0.9),
        Vec3::new(0.45, 0.6, 1.9),
        boxp,
        te([1.0; 4], 0, false, 0.0),
        ExtraParams::default(),
        "",
    );
    a.pcode = LL_PCODE_LEGACY_AVATAR;
    a.full_id = r.id;
    a.name_values = format!("FirstName STRING RW SV {}\nLastName STRING RW SV {}", r.first, r.last);
    a
}

/// The first far resident (coarse location only, with a height), and the
/// update that draws it where its coarse location put it, as when the
/// simulator finally sends a far avatar (AURORA_DEMO_CAMERA=zoom-unloaded).
pub fn drawn_late() -> Option<(Uuid, Vec<NetEvent>)> {
    let (k, r) = residents().iter().enumerate().find(|(_, r)| !r.drawn && r.range.is_some())?;
    let pos = place(k, r.range?);
    let events = vec![NetEvent::ObjectUpdates {
        handle: HANDLE,
        objects: vec![avatar(k, r, pos)],
    }];
    Some((r.id, events))
}

/// The residents: the drawn ones, then where everyone stands for the region
/// (its coarse locations, which also give their status dots). The wolf of
/// the plaza keeps his place, 4.7 m away.
pub fn events() -> Vec<NetEvent> {
    if mode().is_none() {
        return Vec::new();
    }
    let mut objects = Vec::new();
    let mut coarse = Vec::new();
    for (k, r) in residents().iter().enumerate() {
        let pos = place(k, r.range.unwrap_or(150.0));
        coarse.push((r.id, if r.range.is_some() { pos } else { pos.with_z(0.0) }));
        if !r.drawn || r.id == DEMO_LOUP {
            continue;
        }
        objects.push(avatar(k, r, pos));
    }
    vec![
        NetEvent::ObjectUpdates { handle: HANDLE, objects },
        NetEvent::CoarseLocations {
            handle: HANDLE,
            positions: coarse,
        },
    ]
}

/// The states of the drawn residents (away, do not disturb, typing,
/// sitting: their animations) and our friends online, sent once the demo's
/// own start is over (it sets the wolf's animations and the friends).
pub fn state_events(time: f64, sent: &mut bool) -> Vec<NetEvent> {
    if *sent || mode().is_none() || time < 2.0 {
        return Vec::new();
    }
    *sent = true;
    let mut events: Vec<NetEvent> = residents()
        .iter()
        .filter(|r| r.drawn)
        .map(|r| {
            let mut anims = vec![(IDLE_ANIM, 1)];
            for (on, anim) in [
                (r.state.away, ANIM_AWAY),
                (r.state.busy, ANIM_DO_NOT_DISTURB),
                (r.state.typing, ANIM_AGENT_TYPE),
                (r.state.sitting, ANIM_AGENT_SIT_GROUND),
            ] {
                if on {
                    anims.push((anim, 1));
                }
            }
            NetEvent::AvatarAnimations {
                avatar: r.id,
                anims,
                sources: Vec::new(),
            }
        })
        .collect();
    events.push(NetEvent::FriendsOnline {
        ids: online_friends(),
        online: true,
    });
    // the crowd is the mock-up's forty: the wolf of the plaza leaves
    if compact() {
        events.push(NetEvent::ObjectsKilled {
            handle: HANDLE,
            local_ids: vec![WOLF_LOCAL_ID],
        });
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_crowd_spreads_inside_the_region() {
        let me = START.extend(floor_at(START.x, START.y) + BODY);
        for (k, r) in crowd().iter().enumerate() {
            let range = r.range.expect("a range");
            let at = place(k, range);
            assert!((at.distance(me) - range).abs() < 0.2, "{k}: {range} m, at {}", at.distance(me));
        }
        assert_eq!(crowd().len(), 40);
    }
}
