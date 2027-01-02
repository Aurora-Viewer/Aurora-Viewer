// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llappearancemgr.cpp, newview/llappearancemgr.h,
//   newview/llavataractions.cpp, newview/llavataractions.h,
//   newview/llinventorybridge.cpp, newview/llinventoryfunctions.cpp,
//   newview/llpanelmaininventory.cpp, newview/llpanelmaininventory.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, protected folders)
//   newview/llviewerinventory.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/rlvdefines.h
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Native inventory commands and their current availability, before presentation.
mod explorer;
mod extra;
use super::menu_layout::{Direction, Entry, Kind, LOCK, TEXT, children};
use super::*;
use crate::world::appearance::Action as Wear;
pub(super) use extra::FolderCache;
pub(super) use extra::process_deferred;

pub(super) enum Command {
    Extra(extra::Command),
    Invoke(InvAction),
    Folder(Uuid),
    Upload(usize, Uuid),
    Empty(Uuid),
    DefaultFolder(Vec<Uuid>),
    /// Out of the Trash, each to the folder it came from, else to the
    /// default folder of its type (`trash_origins`).
    Restore(Vec<Uuid>),
    Delete(Vec<Uuid>, bool),
    Share(Vec<Uuid>),
    Open(Uuid),
    OpenMany(Vec<Uuid>),
    PropertiesMany(Vec<Uuid>),
    Batch(Vec<InvAction>),
    Properties(Uuid),
    BulkPermissions(Vec<Uuid>),
    Rename(Uuid),
    Image(Uuid),
    Protect(Vec<Uuid>),
    /// "Custom color…": the palette window on these folders, "Also color
    /// subfolders" on in the sub-menu or not. Also what the sub-menu is made for.
    FolderColor(Vec<Uuid>, bool),
    /// A color of the folder color sub-menu, or its "Restore default".
    ColorFolders(Vec<Uuid>, Option<[u8; 3]>),
    Reload(Uuid),
    /// "Show in a new window": the folder's tree alone.
    ShowWindow(Uuid),
    /// "Open in a new window": a single folder window on it.
    OpenWindow(Uuid),
    Asset(Uuid),
    Copy(Vec<Uuid>, bool),
    Move(Uuid),
    Paste(Uuid, bool),
    Original(Uuid),
    Links(Uuid),
    Replace(Uuid),
    Group(Vec<Uuid>),
    Ungroup(Uuid),
    Favorite(Vec<Uuid>, bool),
    Worn(crate::ui::context::CtxAction),
    Marketplace(Vec<Uuid>, bool),
    Explorer(explorer::ExplorerCommand),
}

#[derive(Default)]
pub(super) struct Catalog {
    pub entries: Vec<Entry>,
    pub commands: Vec<Option<Command>>,
    pub prepare_outfit: Option<Uuid>,
    /// Complete presentation metadata; never retains executable commands.
    editing: bool,
}
impl Catalog {
    fn add(&mut self, id: impl Into<String>, zone: &str, icon: &str, label: &str, enabled: bool, command: Command) {
        let id = id.into();
        if self.editing && self.entries.iter().any(|e| e.id == id) {
            return;
        }
        let index = if self.editing { usize::MAX } else { self.commands.len() };
        if !self.editing {
            self.commands.push(Some(command));
        }
        self.entries.push(Entry {
            id,
            zone: zone.into(),
            label: label.into(),
            icon: icon.into(),
            enabled: enabled && !self.editing,
            checked: None,
            kind: Kind::Action(index),
            slot: None,
        });
    }
    /// An entry opening a sub-menu of its own content (`Kind::Panel`), drawn
    /// for `command`.
    fn panel(&mut self, id: &str, zone: &str, icon: &str, label: &str, enabled: bool, command: Command) {
        self.add(id, zone, icon, label, enabled, command);
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id)
            && let Kind::Action(index) = entry.kind
        {
            entry.kind = Kind::Panel(index);
        }
    }
    fn group(&mut self, id: &str, zone: &str, icon: &str, label: &str, enabled: bool, direction: Direction, open: bool) -> String {
        if self.editing && self.entries.iter().any(|e| e.id == id) {
            return children(id);
        }
        self.entries.push(Entry {
            id: id.into(),
            zone: zone.into(),
            label: label.into(),
            icon: icon.into(),
            enabled: enabled && !self.editing,
            checked: None,
            kind: Kind::Group { direction, open },
            slot: None,
        });
        children(id)
    }
    fn divider(&mut self, id: &str, zone: &str) {
        if self.editing && self.entries.iter().any(|e| e.id == format!("separator:{id}")) {
            return;
        }
        self.entries.push(Entry {
            id: format!("separator:{id}"),
            zone: zone.into(),
            label: String::new(),
            icon: String::new(),
            enabled: true,
            checked: None,
            kind: Kind::Separator,
            slot: None,
        });
    }
    fn invoke(&mut self, id: &str, zone: &str, icon: &str, label: &str, enabled: bool, action: InvAction) {
        self.add(id, zone, icon, label, enabled, Command::Invoke(action));
    }
    fn slot(&mut self, id: &str, slot: usize) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
            e.slot = Some(slot);
        }
    }
}

pub(super) fn scope(_inv: &Inventory, _id: Uuid) -> String {
    super::menu_layout::SHARED.into()
}

fn creation(c: &mut Catalog, zone: &str, parent: Uuid, enabled: bool) {
    c.add(
        "new-folder",
        zone,
        "folder-filled",
        aurora_i18n::tr!("common-new-folder"),
        enabled,
        Command::Folder(parent),
    );
    for (key, kind, icon, label) in [
        ("new-script", NewItem::Script, "code", aurora_i18n::tr!("common-new-script")),
        (
            "new-note",
            NewItem::Note,
            "file-text-filled",
            aurora_i18n::tr!("common-new-notecard"),
        ),
        (
            "new-gesture",
            NewItem::Gesture,
            "hand-move",
            aurora_i18n::tr!("ui-inventory-context-new-gesture"),
        ),
        (
            "new-material",
            NewItem::Material,
            "droplet-filled",
            aurora_i18n::tr!("ui-inventory-context-new-material"),
        ),
    ] {
        c.invoke(
            key,
            zone,
            icon,
            label,
            enabled,
            InvAction::Create {
                parent,
                kind,
                name: label.into(),
            },
        );
    }
    let clothes = c.group(
        "new-clothes",
        zone,
        "shirt-filled",
        aurora_i18n::tr!("ui-inventory-context-new-clothes"),
        enabled,
        Direction::Horizontal,
        false,
    );
    for (kind, label) in [
        (4, aurora_i18n::tr!("common-new-shirt")),
        (5, aurora_i18n::tr!("ui-inventory-context-new-pants")),
        (6, aurora_i18n::tr!("common-new-shoes")),
        (7, aurora_i18n::tr!("common-new-socks")),
        (8, aurora_i18n::tr!("common-new-jacket")),
        (12, aurora_i18n::tr!("common-new-skirt")),
        (9, aurora_i18n::tr!("common-new-gloves")),
        (10, aurora_i18n::tr!("ui-inventory-context-new-tank-top")),
        (11, aurora_i18n::tr!("ui-inventory-context-new-underpants")),
        (13, aurora_i18n::tr!("ui-inventory-context-new-alpha-mask")),
        (14, aurora_i18n::tr!("common-new-tattoo")),
        (16, aurora_i18n::tr!("ui-inventory-context-new-universal")),
        (15, aurora_i18n::tr!("ui-inventory-context-new-physics-properties")),
    ] {
        c.add(
            format!("create-wearable:{kind}"),
            &clothes,
            "shirt-filled",
            label,
            enabled,
            Command::Invoke(InvAction::Create {
                parent,
                kind: NewItem::Wearable(kind),
                name: label.into(),
            }),
        );
    }
    let body = c.group(
        "new-body",
        zone,
        "man-filled",
        aurora_i18n::tr!("ui-inventory-context-new-body-parts"),
        enabled,
        Direction::Horizontal,
        false,
    );
    for (kind, label) in [
        (0, aurora_i18n::tr!("common-new-shape")),
        (1, aurora_i18n::tr!("common-new-skin")),
        (2, aurora_i18n::tr!("common-new-hair")),
        (3, aurora_i18n::tr!("common-new-eyes")),
    ] {
        c.add(
            format!("create-wearable:{kind}"),
            &body,
            "man-filled",
            label,
            enabled,
            Command::Invoke(InvAction::Create {
                parent,
                kind: NewItem::Wearable(kind),
                name: label.into(),
            }),
        );
    }
    let settings = c.group(
        "new-settings",
        zone,
        "sun-filled",
        aurora_i18n::tr!("ui-inventory-context-new-settings"),
        enabled,
        Direction::Horizontal,
        false,
    );
    for (kind, label) in [
        (0, aurora_i18n::tr!("ui-inventory-context-new-sky")),
        (1, aurora_i18n::tr!("ui-inventory-context-new-water")),
        (2, aurora_i18n::tr!("ui-inventory-context-new-day-cycle")),
    ] {
        c.add(
            format!("create-settings:{kind}"),
            &settings,
            "sun-filled",
            label,
            enabled,
            Command::Invoke(InvAction::Create {
                parent,
                kind: NewItem::Settings(kind),
                name: label.into(),
            }),
        );
    }
    c.invoke(
        "default-permissions",
        zone,
        "shield-lock-filled",
        aurora_i18n::tr!("inventory-default-permissions"),
        true,
        InvAction::DefaultPermissions,
    );
}

pub(super) fn lock_entry() -> Entry {
    Entry {
        id: LOCK.into(),
        zone: "bottom".into(),
        label: aurora_i18n::tr!("inventory-menu-lock-label").into(),
        icon: "lock-filled".into(),
        enabled: true,
        checked: None,
        kind: Kind::Lock,
        slot: Some(0),
    }
}

pub(super) fn build(inv: &Inventory, id: Uuid, st: &InventoryUi, prefs: &InventoryPreferences, facts: &Facts) -> Catalog {
    let mut c = build_mode(inv, id, st, prefs, facts, false, false);
    // Aurora's window: New labelled at the head of every menu, into the
    // row's folder (a folder's own, an item's parent); the Legacy-style
    // window keeps the Legacy Viewer's place for it
    if st.aurora.is_some() {
        explorer::new_first(&mut c.entries);
    }
    c
}

/// The menu of the explorer's empty space, showing `folder`: what acts on
/// the folder shown rather than on the folder itself
/// (`explorer::kept_in_background`).
pub(super) fn build_background(inv: &Inventory, folder: Uuid, st: &InventoryUi, prefs: &InventoryPreferences, facts: &Facts) -> Catalog {
    let mut c = build_mode(inv, folder, st, prefs, facts, false, true);
    c.entries.retain(explorer::kept_in_background);
    // Recent, Worn and Favorites show no folder of their own: what acts on
    // one goes
    if st.tab != 0 {
        c.entries
            .retain(|e| !matches!(e.id.as_str(), "paste" | "paste-link" | "reload" | "properties" | "show-window"));
    }
    explorer::new_first(&mut c.entries);
    c
}

/// Reuse the native definitions, independent of inventory contents and selection.
/// The cached metadata has no command bindings; attachment names stay live.
pub(super) fn editing_entries(live: &[Entry], facts: &Facts) -> Vec<Entry> {
    static ALL: aurora_i18n::Localized<Vec<Entry>> = aurora_i18n::Localized::new();
    let mut entries = ALL
        .get(|| {
            build_mode(
                &Inventory::default(),
                Uuid::nil(),
                &InventoryUi::default(),
                &InventoryPreferences::default(),
                &Facts::default(),
                true,
                false,
            )
            .entries
        })
        .clone();
    for (point, hud, name) in &facts.points {
        entries.push(Entry {
            id: format!("attach:{point}"),
            zone: children(if *hud { "attach-hud" } else { "attach-body" }),
            label: if *hud { name.clone() } else { format!("{name} ({point})") },
            icon: "man-filled".into(),
            enabled: false,
            checked: None,
            kind: Kind::Action(usize::MAX),
            slot: None,
        });
    }
    for entry in &mut entries {
        if let Some(current) = live.iter().find(|current| current.id == entry.id) {
            entry.enabled = current.enabled;
            entry.checked = current.checked;
            if matches!(
                (&entry.kind, &current.kind),
                (Kind::Action(_), Kind::Action(_)) | (Kind::Panel(_), Kind::Panel(_))
            ) {
                entry.kind = current.kind.clone();
            }
        }
    }
    for entry in live {
        if !entries.iter().any(|known| known.id == entry.id) {
            entries.push(entry.clone());
        }
    }
    entries
}

#[allow(clippy::too_many_arguments)]
fn build_mode(
    inv: &Inventory,
    id: Uuid,
    st: &InventoryUi,
    prefs: &InventoryPreferences,
    facts: &Facts,
    all: bool,
    background: bool,
) -> Catalog {
    let mut c = Catalog {
        editing: all,
        ..Default::default()
    };
    c.entries.push(lock_entry());
    let folder = inv.folders.get(&id);
    let item = inv.items.get(&id);
    let target = rules::original(inv, id);
    let original = target.and_then(|id| inv.items.get(&id));
    let kind = original.or(item).map_or(-1, |it| it.asset_type);
    let ids = st.selected_ids(id);
    let single = ids.len() == 1;
    let ready = st.pending.is_none();
    let writable = rules::mutable(inv, id);
    let movable = ids.iter().all(|id| rules::relocatable(inv, *id, &prefs.protected));
    let worn = target.is_some_and(|id| facts.worn.contains(&id));
    let trash = rules::in_type(inv, id, 14);
    let linked = item.is_some_and(|it| matches!(it.asset_type, 24 | 25));
    // the empty space of Recent, Worn or Favorites lists no folder: New
    // goes to its type's own folder (a nil parent, `App::apply_inventory_
    // action`), as the Legacy Viewer's creation with no real folder
    // selected (LLPanelMainInventory, findCategoryUUIDForType)
    let shortcut = background && st.tab != 0;
    let to = if shortcut {
        Some(Uuid::nil())
    } else {
        folder.map(|_| id).or_else(|| rules::parent(inv, id))
    };
    let trash_root = folder.is_some_and(|f| f.info.type_default == 14);
    let can_create = ready
        && (shortcut
            || single
                && !trash
                && to.is_some_and(|to| rules::destination(inv, to) && inv.folders.get(&to).is_some_and(|f| f.info.type_default != 16)));
    let new = c.group(
        "new",
        "top",
        "plus",
        aurora_i18n::tr!("inventory-menu-new"),
        can_create,
        Direction::Horizontal,
        false,
    );
    c.slot("new", 0);
    creation(&mut c, &new, to.unwrap_or_default(), can_create);
    if trash_root && !all {
        c.add(
            "empty-trash",
            TEXT,
            "trash-filled",
            aurora_i18n::tr!("common-empty-trash"),
            ready && folder.is_some_and(|f| f.state == FetchState::Fetched && (!f.items.is_empty() || !f.children.is_empty())),
            Command::Empty(id),
        );
        c.add(
            "image",
            TEXT,
            "photo-filled",
            aurora_i18n::tr!("common-image-2"),
            ready && single && writable,
            Command::Image(id),
        );
        c.divider("folder-navigation", TEXT);
        navigation(&mut c, inv, id, single);
        extra::build(&mut c, inv, id, st, prefs, facts, all);
        return c;
    }
    let copyable = clipboard::copy_allowed(inv, &ids);
    c.add(
        "copy",
        "top",
        "copy-filled",
        aurora_i18n::tr!("common-copy-2"),
        ready && copyable,
        Command::Copy(ids.clone(), false),
    );
    c.add(
        "cut",
        "top",
        "cut",
        aurora_i18n::tr!("common-cut"),
        // LLInvFVBridge::canMenuCut: removable too, RLVa's folder locks included
        ready && movable && ids.iter().all(|id| facts.rlva.removable(inv, *id)),
        Command::Copy(ids.clone(), true),
    );
    let paste = ready && single && to.is_some_and(|to| clipboard::paste_allowed(inv, st, to, prefs, facts));
    c.add(
        "paste",
        "top",
        "clipboard-text-filled",
        aurora_i18n::tr!("common-paste"),
        paste,
        Command::Paste(to.unwrap_or_default(), false),
    );
    if !trash || all {
        let favorites_ready = ready
            && ids
                .iter()
                .all(|id| rules::original(inv, *id).is_some_and(|target| !rules::library(inv, target) && target != inv.root));
        let changes: Vec<_> = [true, false]
            .into_iter()
            .filter(|favorite| all || ids.iter().any(|id| rules::is_favorite(inv, *id) != *favorite))
            .collect();
        let favorite_zone = if changes.len() > 1 {
            c.group(
                "favorite",
                "top",
                "star-filled",
                aurora_i18n::tr!("inventory-menu-favorites"),
                favorites_ready,
                Direction::Horizontal,
                false,
            )
        } else {
            "top".into()
        };
        for favorite in changes {
            let key = if favorite_zone == "top" {
                "favorite"
            } else if favorite {
                "favorite-add"
            } else {
                "favorite-remove"
            };
            // The star shows the state the row leaves: empty to add, full to remove.
            c.add(
                key,
                &favorite_zone,
                if favorite { "star" } else { "star-filled" },
                if favorite {
                    aurora_i18n::tr!("common-add-to-favorites")
                } else {
                    aurora_i18n::tr!("common-remove-from-favorites")
                },
                favorites_ready,
                Command::Favorite(ids.clone(), favorite),
            );
            if let Some(last) = c.entries.last_mut() {
                last.checked = Some(!favorite);
            }
        }
    }
    if trash && !all {
        c.add(
            "favorite",
            "top",
            "star-filled",
            aurora_i18n::tr!("inventory-menu-favorites"),
            false,
            Command::Favorite(ids.clone(), true),
        );
    }
    for (key, slot) in [("copy", 4), ("cut", 5), ("paste", 6), ("favorite", 7)] {
        c.slot(key, slot);
    }
    if trash || all {
        c.add(
            "restore",
            TEXT,
            "restore",
            &restore_label(inv, &ids, c.editing),
            ready && movable,
            Command::Restore(ids.clone()),
        );
    }
    if !trash || all {
        if linked || all {
            c.add(
                "original",
                TEXT,
                "external-link-filled",
                aurora_i18n::tr!("ui-inventory-context-find-original"),
                single && target.is_some(),
                Command::Original(target.unwrap_or(id)),
            );
        }
        if folder.is_none() || all {
            let opens = !ids.is_empty()
                && ids.iter().all(|id| {
                    rules::original(inv, *id)
                        .and_then(|id| inv.items.get(&id))
                        .is_some_and(|item| matches!(item.asset_type, 0 | 1 | 2 | 3 | 7 | 10 | 20 | 21 | 56 | 57))
                });
            if opens || !matches!(kind, 5 | 6 | 13) || all {
                c.add(
                    "open",
                    TEXT,
                    if kind == 3 { "location-filled" } else { "folder-open-filled" },
                    if all {
                        aurora_i18n::tr!("inventory-menu-editor-open")
                    } else if kind == 3 {
                        aurora_i18n::tr!("common-teleport")
                    } else {
                        aurora_i18n::tr!("common-open")
                    },
                    opens && !(kind == 3 && facts.landmark_blocked),
                    if single {
                        Command::Open(id)
                    } else {
                        Command::OpenMany(ids.clone())
                    },
                );
            }
            let placeholder = aurora_net::inventory::InvItem::default();
            if let Some(landmark) = original.filter(|it| it.asset_type == 3).or_else(|| all.then_some(&placeholder)) {
                c.invoke(
                    "about-landmark",
                    TEXT,
                    "info-circle-filled",
                    aurora_i18n::tr!("ui-inventory-context-about-landmark"),
                    single && !landmark.asset_id.is_nil(),
                    InvAction::AboutLandmark(landmark.id, landmark.asset_id),
                );
                c.invoke(
                    "copy-landmark-slurl",
                    TEXT,
                    "link-filled",
                    aurora_i18n::tr!("common-copy-slurl"),
                    single && !landmark.asset_id.is_nil(),
                    InvAction::CopyLandmarkSlurl(landmark.asset_id),
                );
                c.invoke(
                    "show-landmark-on-map",
                    TEXT,
                    "map",
                    aurora_i18n::tr!("common-show-on-map"),
                    single && !landmark.asset_id.is_nil(),
                    InvAction::ShowLandmarkOnMap(landmark.asset_id),
                );
            }
            if (kind == 6 && !worn) || all {
                c.invoke(
                    "rez-previous",
                    TEXT,
                    "restore",
                    aurora_i18n::tr!("ui-inventory-context-return-to-last-location"),
                    writable
                        && ids.iter().all(|id| {
                            rules::original(inv, *id).and_then(|id| inv.items.get(&id)).is_some_and(|item| {
                                item.asset_type == 6 && !facts.worn.contains(&item.id) && rules::restorable(item, facts.opensim)
                            })
                        }),
                    InvAction::Restore(target.unwrap_or(id)),
                );
            }
            if let Some(it) = original.or_else(|| all.then_some(&placeholder)) {
                if kind == 20 || all {
                    c.invoke(
                        "play-world",
                        TEXT,
                        "world-filled",
                        aurora_i18n::tr!("ui-inventory-context-play-in-second-life"),
                        single && !it.asset_id.is_nil(),
                        InvAction::Animation {
                            asset: it.asset_id,
                            local: false,
                            start: true,
                        },
                    );
                    c.invoke(
                        "play-local",
                        TEXT,
                        "player-play-filled",
                        aurora_i18n::tr!("common-play-locally"),
                        single && !it.asset_id.is_nil(),
                        InvAction::Animation {
                            asset: it.asset_id,
                            local: true,
                            start: true,
                        },
                    );
                }
                if kind == 1 || all {
                    c.invoke(
                        "play-sound",
                        TEXT,
                        "volume",
                        aurora_i18n::tr!("common-play-locally"),
                        single && !it.asset_id.is_nil(),
                        InvAction::Sound(it.asset_id),
                    );
                    c.invoke(
                        "play-sound-world",
                        TEXT,
                        "world-filled",
                        aurora_i18n::tr!("common-play-in-world"),
                        single && !it.asset_id.is_nil(),
                        InvAction::TriggerSound(it.asset_id),
                    );
                }
                if kind == 56 || all {
                    c.invoke(
                        "apply-environment",
                        TEXT,
                        "sun-filled",
                        aurora_i18n::tr!("common-apply-to-myself-only"),
                        single && !it.asset_id.is_nil(),
                        InvAction::Environment(it.asset_id, it.flags),
                    );
                    c.invoke(
                        "apply-save-parcel",
                        TEXT,
                        "map-pin-filled",
                        aurora_i18n::tr!("parcel-environment-apply-save"),
                        single && crate::world::inventory::actions::environment_applies_locally(it) && !facts.environment_locked,
                        InvAction::EnvironmentSaveParcel(it.asset_id, it.flags),
                    );
                }
            }
            let selected: Vec<_> = ids.iter().filter_map(|id| rules::original(inv, *id)).collect();
            if kind == 21 || all {
                let active = selected.iter().all(|id| facts.active_gestures.contains(id));
                c.invoke(
                    "gesture-active",
                    TEXT,
                    "check",
                    if all {
                        aurora_i18n::tr!("inventory-menu-editor-gesture")
                    } else if active {
                        aurora_i18n::tr!("gesture-deactivate")
                    } else {
                        aurora_i18n::tr!("gesture-activate")
                    },
                    ready && !selected.is_empty() && selected.iter().all(|id| !rules::library(inv, *id)),
                    InvAction::Gesture(crate::ui::gestures::Action::Active(selected.clone(), !active)),
                );
                c.invoke(
                    "gesture-play",
                    TEXT,
                    "player-play-filled",
                    aurora_i18n::tr!("common-play"),
                    single && ready,
                    InvAction::Gesture(crate::ui::gestures::Action::Play(target.unwrap_or(id))),
                );
            }
            if all || (single && original.is_some_and(|it| (matches!(it.asset_type, 5 | 13)) && facts.worn.contains(&it.id))) {
                c.add(
                    "edit-worn",
                    TEXT,
                    "pencil-filled",
                    aurora_i18n::tr!("common-edit"),
                    original.is_some_and(|item| rules::held(inv, item) & rules::MODIFY != 0),
                    Command::Worn(crate::ui::context::CtxAction::EditWorn(target.unwrap_or(id))),
                );
            }
            // Resource types and unresolved links have no attachment controls.
            if (target.is_some() && matches!(kind, 5 | 6 | 13)) || all {
                item_attachments(&mut c, inv, target.unwrap_or(id), &selected, &ids, kind, ready, single, facts);
            }
        }
        if folder.is_some() || all {
            let (known, wearable, holds_worn) = {
                let mut cache = st.context_folders.borrow_mut();
                let content = cache.wearables(inv, id);
                (
                    content.is_some(),
                    content.is_some_and(|targets| !targets.is_empty()),
                    content.is_some_and(|targets| facts.worn.iter().any(|id| targets.contains(id))),
                )
            };
            if !all && single && !known && !rules::library(inv, id) {
                c.prepare_outfit = Some(id);
            }
            // Several folders selected: Remove from current outfit takes
            // off each one, as LLFolderBridge::performAction runs
            // "removefromoutfit" (takeOffOutfit) on every selected folder.
            let several = several_folders(inv, &ids, st, facts);
            if wearable || c.prepare_outfit.is_some() || several.is_some() || all {
                let zone = c.group(
                    "attachments",
                    TEXT,
                    "hanger-2-filled",
                    aurora_i18n::tr!("inventory-menu-attachments"),
                    true,
                    Direction::Vertical,
                    true,
                );
                let can_wear = single && !facts.appearance_busy && wearable && !rules::library(inv, id);
                for (key, icon, label, mode) in [
                    (
                        "replace-outfit",
                        "shirt-filled",
                        aurora_i18n::tr!("ui-inventory-context-replace-current-outfit"),
                        crate::world::appearance::WearMode::ReplaceOutfit,
                    ),
                    (
                        "append-outfit",
                        "plus",
                        aurora_i18n::tr!("ui-inventory-context-add-to-current-outfit"),
                        crate::world::appearance::WearMode::Append,
                    ),
                    (
                        "wear-contents",
                        "hanger-2-filled",
                        aurora_i18n::tr!("ui-inventory-context-wear-objects"),
                        crate::world::appearance::WearMode::ReplaceItems,
                    ),
                ] {
                    c.invoke(
                        key,
                        &zone,
                        icon,
                        label,
                        // LLAppearanceMgr::getCanAddToCOF / getCanReplaceCOF:
                        // an RLVa add lock on the folder greys them.
                        ready && can_wear && facts.rlva.folder_allows(id, true),
                        InvAction::Appearance(Wear::WearContents { folder: id, mode }),
                    );
                }
                match several {
                    Some((folders, can_remove)) => c.invoke(
                        "remove-outfit",
                        &zone,
                        "circle-x-filled",
                        aurora_i18n::tr!("ui-inventory-context-remove-from-current-outfit"),
                        ready && can_remove,
                        InvAction::Appearance(Wear::RemoveOutfits(folders)),
                    ),
                    None => c.invoke(
                        "remove-outfit",
                        &zone,
                        "circle-x-filled",
                        aurora_i18n::tr!("ui-inventory-context-remove-from-current-outfit"),
                        // getCanRemoveFromCOF: and its remove lock this one.
                        ready && can_wear && facts.rlva.folder_allows(id, false) && holds_worn,
                        InvAction::Appearance(Wear::RemoveOutfit(id)),
                    ),
                }
            }
        }
        c.divider("metadata", TEXT);
        if folder.is_none() || all {
            c.add(
                "properties",
                TEXT,
                "info-circle-filled",
                aurora_i18n::tr!("common-properties"),
                !ids.is_empty(),
                if single {
                    Command::Properties(id)
                } else {
                    Command::PropertiesMany(ids.clone())
                },
            );
        }
        if all || !single || folder.is_some() {
            c.add(
                "bulk-permissions",
                TEXT,
                "lock-filled",
                aurora_i18n::tr!("inventory-bulk-permissions"),
                ready && ids.iter().any(|id| bulk_permissions::eligible(inv, *id, facts.agent)),
                Command::BulkPermissions(ids.clone()),
            );
        }
        c.add(
            "rename",
            TEXT,
            "pencil-filled",
            aurora_i18n::tr!("common-rename"),
            ready && single && rules::renameable(inv, id),
            Command::Rename(id),
        );
        let share = ready && ids.iter().all(|id| rules::offer(inv, *id, &facts.worn).is_ok());
        c.add(
            "share",
            TEXT,
            "share",
            aurora_i18n::tr!("common-share"),
            share,
            Command::Share(ids.clone()),
        );
        let lockable: Vec<Uuid> = if all {
            vec![id]
        } else {
            ids.iter()
                .copied()
                .filter(|fid| {
                    inv.folders
                        .get(fid)
                        .is_some_and(|f| matches!(f.info.type_default, -1 | 47 | 54) && !f.library)
                })
                .collect()
        };
        if all || !lockable.is_empty() {
            let all_locked = !lockable.is_empty() && lockable.iter().all(|fid| prefs.protected.contains(fid));
            c.add(
                "protect-folder",
                TEXT,
                "lock-filled",
                if all {
                    aurora_i18n::tr!("inventory-menu-editor-protect")
                } else if all_locked {
                    aurora_i18n::tr!("ui-inventory-context-unlock")
                } else {
                    aurora_i18n::tr!("ui-inventory-context-lock")
                },
                true,
                Command::Protect(lockable),
            );
        }
        if prefs.folder_colors_enabled && (all || folder.is_some()) {
            let folders = super::folder_colors::folders(inv, &ids);
            c.panel(
                "folder-color",
                TEXT,
                "palette-filled",
                aurora_i18n::tr!("inventory-folder-color-title"),
                !folders.is_empty(),
                Command::FolderColor(folders, false),
            );
        }
    }
    let organize = c.group(
        "organize",
        TEXT,
        "folder-filled",
        aurora_i18n::tr!("inventory-menu-organize"),
        true,
        Direction::Vertical,
        false,
    );
    c.add(
        "move",
        &organize,
        "folder-filled",
        aurora_i18n::tr!("inventory-move-to"),
        ready && movable,
        Command::Move(id),
    );
    if !trash || all {
        if folder.is_none() || all {
            c.add(
                "default-folder",
                &organize,
                "folder-filled",
                aurora_i18n::tr!("ui-inventory-context-move-to-default-folder"),
                ready && movable,
                Command::DefaultFolder(ids.clone()),
            );
        }
        c.add(
            "group-selection",
            &organize,
            "folder-filled",
            aurora_i18n::tr!("ui-inventory-context-create-folder-from-selection"),
            ready && movable,
            Command::Group(ids.clone()),
        );
        if folder.is_some() || all {
            c.add(
                "ungroup",
                &organize,
                "arrows-maximize",
                aurora_i18n::tr!("ui-inventory-context-ungroup-folder-items"),
                ready
                    && movable
                    && single
                    && folder.is_some_and(|f| {
                        f.state == FetchState::Fetched && (!f.items.is_empty() || !f.children.is_empty()) && f.info.type_default != 47
                    }),
                Command::Ungroup(id),
            );
        }
    }
    c.divider("links", &organize);
    let paste_links = ready
        && single
        && !st.cut
        && to.is_some_and(|to| rules::paste_allowed(inv, &st.clipboard, to, false, true, &prefs.protected, &facts.worn));
    c.add(
        "paste-link",
        &organize,
        "link-filled",
        aurora_i18n::tr!("ui-inventory-context-paste-as-link"),
        paste_links,
        Command::Paste(to.unwrap_or_default(), true),
    );
    if !linked || all {
        c.add(
            "find-links",
            &organize,
            "link-filled",
            aurora_i18n::tr!("ui-inventory-context-find-all-links"),
            single,
            Command::Links(id),
        );
    }
    // Aurora's own advanced search runs in the list it was asked from: the
    // texture picker's list has none (nor has the Legacy Viewer the entry)
    if st.ui_id != super::picker_menu::PICKER || all {
        extra::similar(&mut c, &organize, inv, id, single, all);
    }
    if item.is_some() || all {
        c.add(
            "replace-links",
            &organize,
            "link-filled",
            aurora_i18n::tr!("common-replace-links"),
            single && ready && target.is_some() && !rules::library(inv, id),
            Command::Replace(target.unwrap_or(id)),
        );
    }
    let placeholder = aurora_net::inventory::InvItem::default();
    if let Some(it) = item
        .filter(|it| !trash && super::context::exposes_asset_uuid(it.asset_type))
        .or_else(|| all.then_some(&placeholder))
    {
        let asset = super::context::copyable_asset_uuid(inv, it, facts.god);
        c.add(
            "asset-uuid",
            &organize,
            "copy-filled",
            aurora_i18n::tr!("ui-inventory-context-copy-object-uuid"),
            single && asset.is_some(),
            Command::Asset(asset.unwrap_or_default()),
        );
    }
    if !trash || all {
        c.divider("marketplace", &organize);
        for (copy, key, label) in [
            (
                true,
                "marketplace-copy",
                aurora_i18n::tr!("ui-inventory-context-copy-to-marketplace-listings"),
            ),
            (
                false,
                "marketplace-move",
                aurora_i18n::tr!("ui-inventory-context-move-to-marketplace-listings"),
            ),
        ] {
            c.add(
                key,
                &organize,
                "tag-filled",
                label,
                ready && st.merchant && rules::marketplace(inv, &ids, copy, &prefs.protected, &facts.worn).is_ok(),
                Command::Marketplace(ids.clone(), copy),
            );
        }
        if folder.is_some() || all {
            c.divider("uploads", &organize);
            if prefs.upload_here_enabled {
                c.invoke(
                    "upload-assets-here",
                    &organize,
                    "file-upload-filled",
                    aurora_i18n::tr!("inventory-upload-assets-here"),
                    ready && single && can_create && !st.imports_busy,
                    InvAction::UploadAssets(id),
                );
            }
            let upload = c.group(
                "upload-folder",
                &organize,
                "file-upload-filled",
                aurora_i18n::tr!("ui-inventory-context-use-as-default-folder-for"),
                can_create,
                Direction::Horizontal,
                false,
            );
            for (slot, label) in [
                aurora_i18n::tr!("ui-inventory-context-image-loads"),
                aurora_i18n::tr!("ui-inventory-context-sound-loads"),
                aurora_i18n::tr!("ui-inventory-context-animation-loads"),
                aurora_i18n::tr!("ui-inventory-context-model-loads"),
                aurora_i18n::tr!("ui-inventory-context-pbr-material-loads"),
            ]
            .iter()
            .enumerate()
            {
                c.add(
                    format!("upload:{slot}"),
                    &upload,
                    "file-upload-filled",
                    label,
                    can_create,
                    Command::Upload(slot, id),
                );
                if let Some(e) = c.entries.last_mut() {
                    e.checked = Some(prefs.upload_folders[slot] == id);
                }
            }
        }
        c.divider("image", TEXT);
        c.add(
            "image",
            TEXT,
            "photo-filled",
            aurora_i18n::tr!("common-image-2"),
            ready && single && writable && !linked,
            Command::Image(id),
        );
    }
    if folder.is_some() || all {
        c.divider("folder-navigation", TEXT);
        navigation(&mut c, inv, id, single);
    }
    if trash || all {
        c.divider("purge", TEXT);
        c.add(
            "purge",
            TEXT,
            "trash-filled",
            aurora_i18n::tr!("ui-inventory-context-purge-object"),
            ready && super::delete::allowed(inv, &ids, prefs, facts),
            Command::Delete(ids.clone(), true),
        );
    }
    if all {
        c.add(
            "empty-trash",
            TEXT,
            "trash-filled",
            aurora_i18n::tr!("common-empty-trash"),
            false,
            Command::Empty(id),
        );
    }
    if !trash || all {
        // LLInvFVBridge::canMenuDelete (isItemRemovable(false)): Delete
        // stays enabled on a worn selection, and asks to take it off first
        // ("DeleteWornItems", `confirm_or_run`). No row of its own, as in
        // the Legacy Viewer.
        let detach = ready && super::delete::detach_allowed(inv, &ids, prefs, facts);
        c.add(
            "delete",
            "bottom",
            "trash-filled",
            aurora_i18n::tr!("common-delete"),
            ready && (super::delete::allowed(inv, &ids, prefs, facts) || detach),
            Command::Delete(ids, false),
        );
        c.slot("delete", 7);
    }
    extra::build(&mut c, inv, id, st, prefs, facts, all);
    explorer::build(&mut c, inv, id, st, prefs, facts, all, background);
    if !all {
        super::listings::restrict(&mut c, inv, id);
    }
    c
}

/// A selection of several folders that hold something to wear: the folders,
/// and whether Remove from current outfit takes something off (#5943), as
/// LLFolderBridge::performAction runs "removefromoutfit" (takeOffOutfit) on
/// every selected folder. Firestorm's menu of several folders keeps only the
/// entries every one of them has: each must hold wearables
/// (buildContextMenuFolderOptions, checkFolderForContentsOfType), and none
/// may be in the Library, the Trash or the Marketplace Listings, where it
/// adds none. A visible difference from Firestorm: it greys the entry when
/// one folder has nothing worn (getCanRemoveFromCOF of each bridge); it is
/// offered here as soon as one of them has, as #5943 asks, since taking off
/// a folder with nothing worn changes nothing. Every folder must be loaded
/// (takeOffOutfit plans on complete folders) and allowed by its RLVa remove
/// lock. The folders' contents come from `FolderCache`, walked once per
/// change of the inventory, not at every frame of the open menu.
fn several_folders(inv: &Inventory, ids: &[Uuid], st: &InventoryUi, facts: &Facts) -> Option<(Vec<Uuid>, bool)> {
    let marketplace = crate::world::marketplace::root(inv);
    if ids.len() < 2
        || !ids.iter().all(|id| {
            inv.folders.contains_key(id)
                && !rules::library(inv, *id)
                && !rules::in_type(inv, *id, 14)
                && marketplace.is_none_or(|root| !rules::under(inv, *id, root) && *id != root)
        })
    {
        return None;
    }
    let mut cache = st.context_folders.borrow_mut();
    let outfits = cache.outfits(inv, ids);
    // a folder not loaded yet may hold wearables: the entry shows, greyed
    if outfits
        .iter()
        .any(|content| content.as_ref().is_ok_and(|targets| targets.is_empty()))
    {
        return None;
    }
    let loaded = outfits.iter().all(|content| content.is_ok());
    let unlocked = ids.iter().all(|id| facts.rlva.folder_allows(*id, false));
    // what takeOffOutfit can take off: neither a required body part nor the
    // bridge (`appearance::plan`'s Remove)
    let any_worn = outfits.iter().flatten().flatten().any(|target| {
        facts.worn.contains(target)
            && inv.items.get(target).is_some_and(|it| it.asset_type != 13)
            && !crate::world::appearance::is_bridge(inv, *target)
    });
    Some((ids.to_vec(), loaded && unlocked && any_worn && !facts.appearance_busy))
}

fn navigation(c: &mut Catalog, inv: &Inventory, id: Uuid, single: bool) {
    c.add(
        "reload",
        TEXT,
        "refresh",
        aurora_i18n::tr!("ui-inventory-context-reload-folder"),
        single && id != inv.root && id != inv.lib_root,
        Command::Reload(id),
    );
    c.add(
        "show-window",
        TEXT,
        "external-link-filled",
        aurora_i18n::tr!("ui-inventory-context-show-in-a-new-window"),
        single,
        Command::ShowWindow(id),
    );
    c.add(
        "open-window",
        TEXT,
        "folder-open-filled",
        aurora_i18n::tr!("ui-inventory-context-open-in-a-new-window"),
        single,
        Command::OpenWindow(id),
    );
}

/// Asset types of what an avatar wears.
const CLOTHING: i32 = 5;
const OBJECT: i32 = 6;
const BODY_PART: i32 = 13;

/// What "Take off / Detach" takes off a worn selection of these asset
/// types: the clothing and the objects, the body parts left out (they are
/// only replaced), as the Worn list does (`appearance::items::remove_item`).
/// None when something else is chosen, nothing can come off, or RLVa holds
/// one of them.
fn take_off_items(worn: &[(Uuid, i32)], can_remove: impl Fn(Uuid) -> bool) -> Option<Vec<Uuid>> {
    if worn.iter().any(|(_, kind)| !matches!(*kind, CLOTHING | OBJECT | BODY_PART)) {
        return None;
    }

    let items: Vec<Uuid> = worn.iter().filter(|(_, kind)| *kind != BODY_PART).map(|(id, _)| *id).collect();
    if items.is_empty() || !items.iter().all(|id| can_remove(*id)) {
        return None;
    }

    Some(items)
}

/// The entry's name: Detach for objects alone, both names for a mix (#6286).
fn take_off_label(worn: &[(Uuid, i32)]) -> &'static str {
    let has = |wanted: i32| worn.iter().any(|(_, kind)| *kind == wanted);

    match (has(OBJECT), has(CLOTHING)) {
        (true, true) => aurora_i18n::tr!("inventory-menu-editor-detach"),
        (true, false) => aurora_i18n::tr!("ui-inventory-context-detach-from-yourself"),
        _ => aurora_i18n::tr!("common-remove"),
    }
}

#[allow(clippy::too_many_arguments)]
fn item_attachments(
    c: &mut Catalog,
    inv: &Inventory,
    target: Uuid,
    selected: &[Uuid],
    ids: &[Uuid],
    kind: i32,
    ready: bool,
    single: bool,
    facts: &Facts,
) {
    let objects = !selected.is_empty() && selected.iter().all(|id| inv.items.get(id).is_some_and(|it| it.asset_type == 6));
    let worn_objects = objects && selected.iter().all(|id| facts.worn.contains(id));
    if worn_objects || c.editing {
        c.add(
            "touch-worn",
            TEXT,
            "click-filled",
            aurora_i18n::tr!("ui-context-touch"),
            single && facts.touchable.contains(&target),
            Command::Worn(crate::ui::context::CtxAction::TouchWorn(target)),
        );
        c.add(
            "edit-worn",
            TEXT,
            "pencil-filled",
            aurora_i18n::tr!("common-edit"),
            single,
            Command::Worn(crate::ui::context::CtxAction::EditWorn(target)),
        );
    }
    let zone = c.group(
        "attachments",
        TEXT,
        "hanger-2-filled",
        aurora_i18n::tr!("inventory-menu-attachments"),
        true,
        Direction::Vertical,
        true,
    );
    let wear = ready
        && !facts.appearance_busy
        && selected.len() == ids.len()
        && selected.iter().all(|id| {
            !facts.worn.contains(id)
                && !rules::library(inv, *id)
                && !rules::in_type(inv, *id, 14)
                && inv.items.get(id).is_some_and(|it| matches!(it.asset_type, 5 | 6 | 13))
        });
    // The entries clicked (links or items), one per original when the
    // selection is complete: a link is worn by its own folder's locks.
    let entries = if selected.len() == ids.len() { ids } else { selected };
    // RLVa: what a lock forbids is greyed (ERlvWearMask in LLObjectBridge
    // and LLWearableBridge::buildContextMenu, llinventorybridge.cpp, which
    // ask for the entry itself: canAttach(item), canWear(item)).
    let rlva = |point: u8, replace: bool| {
        entries.iter().all(|id| {
            let wear = facts.rlva.wear(inv, *id, point);
            if replace { wear.replace } else { wear.add }
        })
    };
    if !worn_objects || c.editing {
        c.invoke(
            "wear",
            &zone,
            "shirt-filled",
            aurora_i18n::tr!("common-wear"),
            wear && single && rlva(0, true),
            InvAction::Appearance(Wear::WearItem {
                item: target,
                replace: true,
                point: 0,
            }),
        );
        c.invoke(
            "add",
            &zone,
            "plus",
            aurora_i18n::tr!("common-add"),
            wear && rlva(0, false) && selected.iter().all(|id| inv.items.get(id).is_some_and(|it| it.asset_type != 13)),
            InvAction::Appearance(Wear::WearItems {
                items: entries.to_vec(),
                replace: false,
                point: 0,
            }),
        );
        if kind == 6 || c.editing {
            for hud in [false, true] {
                let attach = c.group(
                    if hud { "attach-hud" } else { "attach-body" },
                    &zone,
                    if hud { "device-desktop-filled" } else { "man-filled" },
                    if hud {
                        aurora_i18n::tr!("common-attach-to-hud")
                    } else {
                        aurora_i18n::tr!("common-attach-to")
                    },
                    wear && objects,
                    Direction::Horizontal,
                    false,
                );
                for (point, is_hud, name) in facts.points.iter().filter(|(_, is_hud, _)| *is_hud == hud) {
                    let label = if *is_hud { name.clone() } else { format!("{name} ({point})") };
                    c.add(
                        format!("attach:{point}"),
                        &attach,
                        "man-filled",
                        &label,
                        wear && objects && rlva(*point, false),
                        Command::Invoke(InvAction::Appearance(Wear::WearItems {
                            items: entries.to_vec(),
                            replace: false,
                            point: *point,
                        })),
                    );
                }
            }
        }
    }
    if selected.iter().any(|id| facts.worn.contains(id)) || c.editing {
        let worn: Vec<(Uuid, i32)> = selected
            .iter()
            .filter(|id| facts.worn.contains(id))
            .filter_map(|id| inv.items.get(id).map(|it| (*id, it.asset_type)))
            .collect();
        // every entry chosen is worn, or nothing comes off
        let whole = selected.len() == ids.len() && worn.len() == selected.len();
        let items = whole.then(|| take_off_items(&worn, |id| facts.rlva.can_remove(id))).flatten();

        c.invoke(
            "detach",
            &zone,
            "circle-x-filled",
            if c.editing {
                aurora_i18n::tr!("inventory-menu-editor-detach")
            } else {
                take_off_label(&worn)
            },
            ready && !facts.appearance_busy && items.is_some(),
            InvAction::Appearance(Wear::RemoveItems(items.unwrap_or_default())),
        );
    }
}

/// Where Restore puts `id` back: the folder it went to the Trash from
/// (Windows' Recycle Bin), else the Legacy Viewer's place, the default
/// folder of its type (LLItemBridge::restoreItem / LLFolderBridge::restoreItem,
/// indra/newview/llinventorybridge.cpp).
fn restore_folder(inv: &Inventory, id: Uuid) -> Option<Uuid> {
    inv.trash_origins.origin(inv, id).or_else(|| rules::default_folder(inv, id))
}

/// "Restore to “Clothes”" when every entry came from one folder still
/// there, "Restore to their folders" when some came from others, the Legacy
/// Viewer's "Restore" when none is known.
fn restore_label(inv: &Inventory, ids: &[Uuid], editing: bool) -> String {
    let origins: Vec<Option<Uuid>> = ids.iter().map(|id| inv.trash_origins.origin(inv, *id)).collect();
    match origins.first() {
        Some(Some(first)) if !editing && origins.iter().all(|o| *o == Some(*first)) => {
            aurora_i18n::tr!("inventory-restore-to", folder = rules::name(inv, *first))
        }
        _ if !editing && origins.iter().any(Option::is_some) => aurora_i18n::tr!("inventory-restore-to-origins").to_owned(),
        _ => aurora_i18n::tr!("ui-inventory-context-restore-object").to_owned(),
    }
}

/// The properties of `ids`, each in a window of its own (one already open
/// for an item is kept, not doubled), the list free behind them.
pub(super) fn properties_windows(st: &mut InventoryUi, ids: Vec<Uuid>) {
    for id in ids {
        if !st
            .windows
            .iter()
            .any(|window| matches!(window.state.dialog, Some(EditDialog::Properties(item)) if item == id))
        {
            let state = InventoryUi {
                ui_id: Uuid::new_v4(),
                dialog: Some(EditDialog::Properties(id)),
                ..Default::default()
            };
            st.windows.push(InventoryWindow {
                id: state.ui_id,
                root: Uuid::nil(),
                additional: false,
                state: Box::new(state),
                open: false,
            });
        }
    }
}

pub(super) fn execute(
    command: Command,
    ui: &egui::Ui,
    inv: &Inventory,
    st: &mut InventoryUi,
    prefs: &mut InventoryPreferences,
    facts: &Facts,
    actions: &mut Vec<InvAction>,
) {
    // a command chosen from a menu is the user's choice of the selection
    // it acts on: a copied folder still waiting is not selected over it
    // (`PendingSelect`)
    st.drop_copied();
    let mut submit = |plan: Result<Mutation, String>| match plan {
        Ok(m) => actions.push(InvAction::Edit(m)),
        Err(reason) => {
            st.message = reason;
            st.consume_clipboard = false;
        }
    };
    match command {
        Command::Extra(command) => extra::execute(command, ui, inv, st, prefs, facts, actions),
        Command::Invoke(action) => actions.push(action),
        // nil: from Recent, Worn or Favorites, at the top
        Command::Folder(id) => super::context::new_folder(st, actions, if id.is_nil() { inv.root } else { id }, false),
        Command::Upload(slot, id) => prefs.upload_folders[slot] = id,
        Command::Empty(id) => st.dialog = Some(EditDialog::Empty(id)),
        Command::DefaultFolder(ids) => {
            let plan = ids.iter().try_fold(Mutation::default(), |mut plan, id| {
                let to = rules::default_folder(inv, *id).ok_or_else(|| aurora_i18n::tr!("common-folder-not-found").to_owned())?;
                let change = rules::move_selection(inv, &[*id], to, &prefs.protected, &facts.worn)?;
                plan.operations.extend(change.operations);
                plan.refresh.extend(change.refresh);
                Ok::<_, String>(plan)
            });
            submit(plan);
        }
        Command::Restore(ids) => {
            let plan = ids.iter().try_fold(Mutation::default(), |mut plan, id| {
                let to = restore_folder(inv, *id).ok_or_else(|| aurora_i18n::tr!("common-folder-not-found").to_owned())?;
                let change = rules::move_selection(inv, &[*id], to, &prefs.protected, &facts.worn)?;
                plan.operations.extend(change.operations);
                plan.refresh.extend(change.refresh);
                Ok::<_, String>(plan)
            });
            submit(plan);
        }
        Command::Delete(ids, purge) => {
            if purge {
                // Permanent delete always asks (PurgeSelectedItems has no ignore).
                st.dialog = Some(EditDialog::Delete {
                    ids,
                    purge: true,
                    from_places: false,
                });
            } else {
                super::delete::confirm_or_run(inv, st, prefs, facts, actions, ids);
            }
        }
        Command::Share(ids) => {
            st.share_items = ids;
            // LLAvatarActions::shareWithAvatars: allow_multiple true
            st.share_picker.open(&format!("inventory_share_{}", st.ui_id), true);
        }
        Command::Open(id) => super::context::open(inv, id, st, actions),
        Command::OpenMany(ids) => {
            for id in ids {
                super::context::open(inv, id, st, actions);
            }
        }
        Command::Batch(batch) => actions.extend(batch),
        Command::PropertiesMany(ids) => properties_windows(st, ids),
        Command::Properties(id) => {
            st.property_edit = None;
            st.dialog = Some(EditDialog::Properties(id));
        }
        Command::BulkPermissions(ids) => st.open_bulk_permissions(ids),
        Command::Rename(id) => st.begin_rename(inv, id),
        Command::Image(id) => st.thumbnail.open(id),
        Command::Protect(ids) => {
            // The Legacy Viewer shows Protect and Unprotect as two entries, each
            // acting on every selected folder: LLInventoryAction::doToSelected
            // (indra/newview/llinventoryfunctions.cpp) calls LLFolderBridge's
            // protect_folder / unprotect_folder (indra/newview/llinventorybridge.cpp,
            // FIRE-29342) for each of them. Aurora keeps one toggle entry and
            // applies it to the whole selection: all locked -> unlock them all,
            // otherwise lock them all.
            let all_locked = !ids.is_empty() && ids.iter().all(|id| prefs.protected.contains(id));
            if all_locked {
                for id in ids {
                    prefs.protected.remove(&id);
                }
            } else {
                for id in ids {
                    prefs.protected.insert(id);
                }
            }
        }
        Command::FolderColor(ids, subfolders) => {
            let selected = super::folder_colors::folders(inv, &st.selection);
            st.folder_color = Some(super::folder_colors::Picker::from_submenu(prefs, ids, subfolders, selected));
        }
        Command::ColorFolders(ids, color) => super::folder_colors::set(prefs, &ids, color),
        Command::Reload(id) => {
            st.message.clear();
            actions.push(InvAction::Preview(id, Some(clipboard::focus_id(st))));
        }
        Command::ShowWindow(id) => st.open_folder_window(id),
        Command::OpenWindow(id) => st.open_single_folder_window(id),
        Command::Asset(id) => ui.ctx().copy_text(id.to_string()),
        Command::Copy(ids, cut) => clipboard::store(ui.ctx(), st, ids, cut),
        Command::Move(id) => st.begin_move_to(id),
        Command::Paste(id, link) => clipboard::paste(inv, id, link, st, prefs, facts, actions),
        // The picker's list shows no search: the original is shown in the
        // main inventory, as show_item_original does for any panel
        // (indra/newview/llinventoryfunctions.cpp).
        Command::Original(id) if st.ui_id == super::picker_menu::PICKER => actions.push(InvAction::ShowMain(id)),
        Command::Original(id) => st.show_original(inv, id),
        Command::Links(id) if super::hosted_panel(st.ui_id) => actions.push(InvAction::FindLinks(id)),
        Command::Links(id) => {
            st.find_links(id);
        }
        Command::Replace(id) => st.begin_replace_links(id),
        Command::Group(ids) => super::context::submit_named(st, actions, rules::group(inv, &ids, &prefs.protected)),
        Command::Ungroup(id) => st.dialog = Some(EditDialog::Ungroup(id)),
        Command::Favorite(ids, favorite) => submit(if ids.len() == 1 {
            rules::toggle_favorite(inv, ids[0])
        } else {
            rules::set_favorites(inv, &ids, favorite)
        }),
        Command::Worn(action) => crate::ui::context::request(ui.ctx(), action),
        Command::Marketplace(ids, copy) => submit(rules::marketplace(inv, &ids, copy, &prefs.protected, &facts.worn)),
        Command::Explorer(command) => explorer::execute(command, ui, inv, st, prefs, facts, actions),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    /// #6286: clothing and objects chosen together come off together, and
    /// a body part in the selection no longer greys the entry.
    #[test]
    fn a_mixed_worn_selection_takes_off_together() {
        let [shirt, ring, skin, note] = [1, 2, 3, 4].map(Uuid::from_u128);
        let free = |_| true;

        let mixed = [(shirt, CLOTHING), (ring, OBJECT)];
        assert_eq!(take_off_items(&mixed, free), Some(vec![shirt, ring]));
        assert_eq!(take_off_label(&mixed), aurora_i18n::tr!("inventory-menu-editor-detach"));

        // a body part is only replaced: it stays on, the rest comes off
        let with_skin = [(shirt, CLOTHING), (skin, BODY_PART), (ring, OBJECT)];
        assert_eq!(take_off_items(&with_skin, free), Some(vec![shirt, ring]));
        assert_eq!(take_off_items(&[(skin, BODY_PART)], free), None);

        // anything else in the selection, or an RLVa lock, refuses it all
        assert_eq!(take_off_items(&[(shirt, CLOTHING), (note, 7)], free), None);
        assert_eq!(take_off_items(&mixed, |id| id != ring), None);
        assert_eq!(take_off_items(&[], free), None);

        let objects = [(ring, OBJECT)];
        assert_eq!(
            take_off_label(&objects),
            aurora_i18n::tr!("ui-inventory-context-detach-from-yourself")
        );
        assert_eq!(take_off_label(&[(shirt, CLOTHING)]), aurora_i18n::tr!("common-remove"));
    }

    pub(super) fn facts() -> Facts {
        Facts {
            agent: Uuid::nil(),
            worn: HashSet::new(),
            worn_labels: Default::default(),
            worn_at: Default::default(),
            points: vec![(1, false, "Chest".into()), (31, true, "Center".into())],
            appearance_busy: false,
            active_gestures: Default::default(),
            touchable: Default::default(),
            names: Default::default(),
            ..Default::default()
        }
    }
    fn inventory() -> Inventory {
        let mut inv = Inventory::default();
        crate::world::inventory::demo::seed(&mut inv, Uuid::from_u128(2));
        inv
    }
    /// #5943: several folders selected, Remove from current outfit takes off
    /// each of them as soon as one has something worn, greyed when none has.
    #[test]
    fn remove_from_outfit_takes_off_several_selected_folders() {
        use aurora_net::inventory::{InvFolder, InvItem};
        let mut inv = inventory();
        let [a, b] = [Uuid::from_u128(9_500), Uuid::from_u128(9_501)];
        let [hat, ring] = [Uuid::from_u128(9_510), Uuid::from_u128(9_511)];
        inv.created_folders(
            [a, b]
                .map(|id| InvFolder {
                    id,
                    parent: inv.root,
                    name: "Worn bits".into(),
                    type_default: -1,
                    ..Default::default()
                })
                .into(),
        );
        inv.add_items(
            [(hat, a), (ring, b)]
                .map(|(id, parent)| InvItem {
                    id,
                    parent,
                    name: "Object".into(),
                    inv_type: 6,
                    asset_type: 6,
                    ..Default::default()
                })
                .into(),
        );
        let shape = Uuid::from_u128(9_512);
        inv.add_items(vec![InvItem {
            id: shape,
            parent: a,
            name: "Shape".into(),
            inv_type: 18,
            asset_type: 13,
            ..Default::default()
        }]);
        let st = InventoryUi {
            selection: [a, b].into(),
            ..Default::default()
        };
        let prefs = InventoryPreferences::default();
        let remove = |facts: &Facts| {
            let c = build(&inv, a, &st, &prefs, facts);
            let entry = c.entries.iter().find(|e| e.id == "remove-outfit").expect("offered for two folders");
            let Kind::Action(index) = entry.kind else { panic!() };
            let folders = match &c.commands[index] {
                Some(Command::Invoke(InvAction::Appearance(Wear::RemoveOutfits(folders)))) => folders.clone(),
                _ => panic!("takes off every selected folder"),
            };
            (entry.enabled, folders)
        };
        let mut facts = facts();
        assert_eq!(remove(&facts), (false, vec![a, b]), "nothing worn");
        // a worn shape is never taken off: still nothing to remove
        facts.worn.insert(shape);
        assert_eq!(remove(&facts), (false, vec![a, b]), "only a body part worn");
        facts.worn.insert(ring);
        assert_eq!(remove(&facts), (true, vec![a, b]), "one folder has something worn");
        facts.appearance_busy = true;
        assert!(!remove(&facts).0, "an outfit change is running");
        // a folder with nothing to wear in the selection: not the entry of
        // several folders, as Firestorm keeps only what every folder has
        // (the clicked folder's own stays greyed, as before)
        let empty = Uuid::from_u128(9_502);
        inv.created_folders(vec![InvFolder {
            id: empty,
            parent: inv.root,
            name: "Notes".into(),
            type_default: -1,
            ..Default::default()
        }]);
        inv.generation += 1;
        let st = InventoryUi {
            selection: [a, empty].into(),
            ..Default::default()
        };
        facts.appearance_busy = false;
        let c = build(&inv, a, &st, &prefs, &facts);
        let several = c
            .commands
            .iter()
            .any(|command| matches!(command, Some(Command::Invoke(InvAction::Appearance(Wear::RemoveOutfits(_))))));
        assert!(!several, "a folder holds nothing to wear");
        assert!(c.entries.iter().filter(|e| e.id == "remove-outfit").all(|e| !e.enabled));
    }
    /// The menu of a folder of thousands made its list of what can be worn
    /// again at every frame it was open. It is kept between frames, and made
    /// again as soon as something in the inventory changes; what is worn and
    /// an outfit change under way are asked at every frame.
    #[test]
    fn a_folders_wearables_are_kept_between_frames_and_follow_the_inventory() {
        use aurora_net::inventory::{InvFolder, InvItem};
        let mut inv = inventory();
        let [folder, inner, other] = [9_520, 9_521, 9_522].map(Uuid::from_u128);
        let [hat, ring] = [9_530, 9_531].map(Uuid::from_u128);
        let named = |id, parent| InvFolder {
            id,
            parent,
            name: "Closet".into(),
            type_default: -1,
            ..Default::default()
        };
        let object = |id, parent| InvItem {
            id,
            parent,
            name: "Object".into(),
            inv_type: 6,
            asset_type: 6,
            ..Default::default()
        };
        inv.created_folders(vec![named(folder, inv.root), named(inner, folder), named(other, inv.root)]);
        let st = InventoryUi::default();
        let prefs = InventoryPreferences::default();
        // whether each entry shows, and is enabled; the folder still to load
        let menu = |inv: &Inventory, id: Uuid, facts: &Facts| {
            let c = build(inv, id, &st, &prefs, facts);
            let entry = |key: &str| c.entries.iter().find(|e| e.id == key).map(|e| e.enabled);
            (entry("append-outfit"), entry("remove-outfit"), c.prepare_outfit)
        };
        let mut facts = facts();
        assert_eq!(menu(&inv, folder, &facts), (None, None, None), "nothing to wear");

        // an object arrives in a subfolder while the menu is open
        inv.add_items(vec![object(hat, inner)]);
        assert_eq!(menu(&inv, folder, &facts), (Some(true), Some(false), None));

        // worn, taken off, and an outfit change: the inventory stays the same
        let generation = inv.generation;
        facts.worn.insert(hat);
        assert_eq!(menu(&inv, folder, &facts), (Some(true), Some(true), None), "put on");
        facts.appearance_busy = true;
        assert_eq!(menu(&inv, folder, &facts), (Some(false), Some(false), None), "outfit changing");
        facts.appearance_busy = false;
        facts.worn.clear();
        assert_eq!(menu(&inv, folder, &facts), (Some(true), Some(false), None), "taken off");
        assert_eq!(inv.generation, generation);

        // another folder's menu holds its own
        assert_eq!(menu(&inv, other, &facts), (None, None, None));
        assert_eq!(menu(&inv, folder, &facts), (Some(true), Some(false), None));

        // moved out, and moved in
        inv.add_items(vec![object(hat, other)]);
        assert_eq!(menu(&inv, folder, &facts), (None, None, None), "moved away");
        assert_eq!(menu(&inv, other, &facts), (Some(true), Some(false), None), "moved there");

        // a subfolder to be read again: greyed until it has loaded
        inv.add_items(vec![object(ring, inner)]);
        assert_eq!(menu(&inv, folder, &facts).0, Some(true));
        inv.mark_unread([inner]);
        assert_eq!(
            menu(&inv, folder, &facts),
            (Some(false), Some(false), Some(folder)),
            "still loading"
        );
        inv.apply(vec![aurora_net::inventory::FolderContents {
            folder_id: inner,
            owner_id: inv.owner,
            version: 2,
            folders: Vec::new(),
            items: vec![object(ring, inner)],
        }]);
        assert_eq!(menu(&inv, folder, &facts), (Some(true), Some(false), None), "loaded");

        // deleted
        inv.remove(&[ring]);
        assert_eq!(menu(&inv, folder, &facts), (None, None, None), "deleted");

        // between two frames without a change, the folder is not walked
        // again: a record written behind the inventory's back goes unseen
        // until the inventory says that it changed
        inv.add_items(vec![object(ring, inner)]);
        assert_eq!(menu(&inv, folder, &facts).0, Some(true));
        inv.items.get_mut(&ring).expect("ring").asset_type = 7;
        assert_eq!(menu(&inv, folder, &facts).0, Some(true), "kept");
        inv.generation += 1;
        assert_eq!(menu(&inv, folder, &facts).0, None, "made again");
    }
    #[test]
    fn upload_assets_here_is_greyed_while_the_importer_is_busy() {
        let mut inv = inventory();
        let folder = Uuid::from_u128(9_600);
        inv.created_folders(vec![aurora_net::inventory::InvFolder {
            id: folder,
            parent: inv.root,
            name: "Tattoos".into(),
            type_default: -1,
            ..Default::default()
        }]);
        for busy in [false, true] {
            let st = InventoryUi {
                imports_busy: busy,
                ..Default::default()
            };
            let c = build(&inv, folder, &st, &InventoryPreferences::default(), &facts());
            let row = c.entries.iter().find(|e| e.id == "upload-assets-here").expect("upload row");
            assert_eq!(row.enabled, !busy, "busy={busy}");
        }
    }

    #[test]
    fn marketplace_inbox_share_menu_checks_transfer_independently_of_rename() {
        let mut inv = inventory();
        let facts = facts();
        let agent = inv.owner;
        crate::world::inventory::demo::seed_received(&mut inv, agent);
        let item = Uuid::from_u128(8_300_002);
        let st = InventoryUi::default();
        let prefs = InventoryPreferences::default();
        let menu = build(&inv, item, &st, &prefs, &facts);
        assert!(menu.entries.iter().any(|entry| entry.id == "share" && entry.enabled));
        assert!(menu.entries.iter().any(|entry| entry.id == "rename" && !entry.enabled));

        inv.items.get_mut(&item).expect("received object").owner_mask &= !rules::TRANSFER;
        let menu = build(&inv, item, &st, &prefs, &facts);
        assert!(menu.entries.iter().any(|entry| entry.id == "share" && !entry.enabled));
    }

    #[test]
    fn sound_menu_separates_local_and_world_playback_for_items_links_and_bulk_selection() {
        let mut inv = inventory();
        let sound = Uuid::from_u128(8105);
        let link = Uuid::from_u128(8113);
        inv.items.get_mut(&link).expect("link").asset_id = sound;
        let asset = inv.items[&sound].asset_id;
        for ids in [vec![sound], vec![link], vec![sound, link]] {
            let mut st = InventoryUi::default();
            st.selection.extend(ids.iter().copied());
            let c = build(&inv, ids[0], &st, &InventoryPreferences::default(), &facts());
            for (key, label, local) in [
                ("play-sound", aurora_i18n::tr!("common-play-locally"), true),
                ("play-sound-world", aurora_i18n::tr!("common-play-in-world"), false),
            ] {
                let entry = c.entries.iter().find(|e| e.id == key).expect("sound action");
                assert!(entry.enabled);
                assert_eq!(entry.label, label);
                let Kind::Action(index) = entry.kind else { panic!("action") };
                let actions = match c.commands[index].as_ref().expect("command") {
                    Command::Invoke(action) => vec![action],
                    Command::Batch(batch) => batch.iter().collect(),
                    _ => panic!("sound command"),
                };
                assert_eq!(actions.len(), ids.len());
                assert!(
                    actions
                        .iter()
                        .all(|action| matches!(action, InvAction::Sound(id) if local && *id == asset)
                            || matches!(action, InvAction::TriggerSound(id) if !local && *id == asset))
                );
            }
        }
        inv.items.get_mut(&sound).expect("sound").asset_id = Uuid::nil();
        let c = build(&inv, sound, &InventoryUi::default(), &InventoryPreferences::default(), &facts());
        for key in ["play-sound", "play-sound-world"] {
            assert!(!c.entries.iter().find(|e| e.id == key).expect("sound action").enabled);
        }
    }

    #[test]
    fn the_parcel_save_row_is_greyed_while_rlva_holds_the_environment() {
        let mut inv = inventory();
        let item = Uuid::from_u128(8103);
        let settings = inv.items.get_mut(&item).expect("demo item");
        settings.asset_type = 56;
        settings.inv_type = 56;
        settings.asset_id = Uuid::from_u128(4243);
        let enabled = |facts: &Facts| {
            let c = build(&inv, item, &InventoryUi::default(), &InventoryPreferences::default(), facts);
            c.entries
                .iter()
                .find(|e| e.id == "apply-save-parcel")
                .expect("parcel save row")
                .enabled
        };
        assert!(enabled(&facts()));
        let locked = Facts {
            environment_locked: true,
            ..facts()
        };
        assert!(!enabled(&locked));
    }

    #[test]
    fn the_parcel_save_row_takes_a_no_copy_or_no_modify_environment() {
        use crate::world::inventory::actions::{COPY, MODIFY, TRANSFER};
        let item = Uuid::from_u128(8103);
        for mask in [MODIFY | TRANSFER, COPY | TRANSFER, 0] {
            let mut inv = inventory();
            let settings = inv.items.get_mut(&item).expect("demo item");
            settings.asset_type = 56;
            settings.inv_type = 56;
            settings.asset_id = Uuid::from_u128(4243);
            settings.base_mask = mask;
            settings.owner_mask = mask;
            let c = build(&inv, item, &InventoryUi::default(), &InventoryPreferences::default(), &facts());
            let row = c.entries.iter().find(|e| e.id == "apply-save-parcel").expect("parcel save row");
            assert!(row.enabled, "mask {mask:#x}");
        }
    }

    #[test]
    fn the_parcel_save_row_takes_an_environment_whoever_owns_it() {
        // AGENTS.md §2's owner cases, with no permission and with all
        let me = Uuid::from_u128(2);
        let group = Uuid::from_u128(4244);
        let item = Uuid::from_u128(8103);
        let facts = Facts { agent: me, ..facts() };
        for (case, owner, group_owned, library) in [
            ("mine", me, false, false),
            ("group-owned", group, true, false),
            ("someone else's", Uuid::from_u128(4245), false, false),
            ("the Library's", Uuid::from_u128(4246), false, true),
        ] {
            for mask in [crate::world::inventory::actions::FULL, 0] {
                let mut inv = inventory();
                let settings = inv.items.get_mut(&item).expect("demo item");
                settings.asset_type = 56;
                settings.inv_type = 56;
                settings.asset_id = Uuid::from_u128(4243);
                settings.base_mask = mask;
                settings.owner_mask = mask;
                settings.owner = owner;
                settings.group_owned = group_owned;
                settings.group_id = if group_owned { group } else { Uuid::nil() };
                let parent = settings.parent;
                if library {
                    inv.folders.get_mut(&parent).expect("demo folder").library = true;
                }
                let c = build(&inv, item, &InventoryUi::default(), &InventoryPreferences::default(), &facts);
                let row = c.entries.iter().find(|e| e.id == "apply-save-parcel").expect("parcel save row");
                assert!(row.enabled, "{case}, mask {mask:#x}");
            }
        }
    }

    #[test]
    fn landmark_destination_actions_use_link_targets_and_require_one_available_asset() {
        let mut inv = inventory();
        let item = Uuid::from_u128(8103);
        let asset = Uuid::from_u128(4242);
        let landmark = inv.items.get_mut(&item).expect("demo item");
        landmark.asset_type = 3;
        landmark.inv_type = 3;
        landmark.asset_id = asset;
        landmark.owner_mask = 0;
        let link = Uuid::from_u128(8113);
        inv.items.get_mut(&link).expect("demo link").asset_id = item;
        for target in [item, link] {
            for multiple in [false, true] {
                let mut st = InventoryUi::default();
                if multiple {
                    st.selection.extend([target, Uuid::from_u128(8100)]);
                }
                let c = build(&inv, target, &st, &InventoryPreferences::default(), &facts());
                for (id, copy) in [("copy-landmark-slurl", true), ("show-landmark-on-map", false)] {
                    let entry = c.entries.iter().find(|e| e.id == id).expect("destination action");
                    assert_eq!(entry.enabled, !multiple);
                    let Kind::Action(index) = entry.kind else { panic!("action") };
                    assert!(
                        matches!(&c.commands[index], Some(Command::Invoke(InvAction::CopyLandmarkSlurl(a))) if copy && *a == asset)
                            || matches!(&c.commands[index], Some(Command::Invoke(InvAction::ShowLandmarkOnMap(a))) if !copy && *a == asset)
                    );
                }
            }
        }
        inv.items.get_mut(&item).expect("landmark").asset_id = Uuid::nil();
        let c = build(&inv, item, &InventoryUi::default(), &InventoryPreferences::default(), &facts());
        assert!(
            c.entries
                .iter()
                .filter(|e| matches!(e.id.as_str(), "copy-landmark-slurl" | "show-landmark-on-map"))
                .all(|e| !e.enabled)
        );
        let c = build(
            &inv,
            Uuid::from_u128(8100),
            &InventoryUi::default(),
            &InventoryPreferences::default(),
            &facts(),
        );
        assert!(
            !c.entries
                .iter()
                .any(|e| matches!(e.id.as_str(), "copy-landmark-slurl" | "show-landmark-on-map"))
        );
    }
    #[test]
    fn incomplete_folder_menus_keep_native_descendant_preparation_out_of_the_inert_catalogue() {
        let mut inv = inventory();
        let folder = Uuid::from_u128(8000);
        let child = Uuid::from_u128(8001);
        inv.folders.get_mut(&child).unwrap().state = FetchState::Unknown;
        let prefs = InventoryPreferences::default();
        let state = InventoryUi::default();
        assert_eq!(build(&inv, folder, &state, &prefs, &facts()).prepare_outfit, Some(folder));
        assert!(
            build_mode(&inv, folder, &state, &prefs, &facts(), true, false)
                .prepare_outfit
                .is_none()
        );
        let mut multi = InventoryUi::default();
        multi.selection.extend([folder, Uuid::from_u128(8100)]);
        assert!(build(&inv, folder, &multi, &prefs, &facts()).prepare_outfit.is_none());
        inv.folders.get_mut(&child).unwrap().state = FetchState::Fetched;
        // A received folder response advances the generation used by caches.
        inv.generation += 1;
        assert!(build(&inv, folder, &state, &prefs, &facts()).prepare_outfit.is_none());
        inv.folders.get_mut(&child).unwrap().state = FetchState::Unknown;
        inv.folders.get_mut(&folder).unwrap().library = true;
        assert!(build(&inv, folder, &state, &prefs, &facts()).prepare_outfit.is_none());
    }

    #[test]
    fn complete_editor_metadata_is_inert_unique_and_covers_native_types_and_selection_states() {
        let mut inv = inventory();
        for (number, kind, flags) in [(8300, 3, 0), (8301, 2, 0), (8302, 13, 15)] {
            let mut item = inv.items[&Uuid::from_u128(8103)].clone();
            item.id = Uuid::from_u128(number);
            item.asset_type = kind;
            item.flags = flags;
            inv.add_items(vec![item]);
        }
        let prefs = InventoryPreferences::default();
        let metadata = build_mode(
            &Inventory::default(),
            Uuid::nil(),
            &InventoryUi::default(),
            &prefs,
            &Facts::default(),
            true,
            false,
        );
        assert!(metadata.commands.is_empty());
        assert!(
            metadata
                .entries
                .iter()
                .all(|e| !matches!(e.kind, Kind::Action(i) if i != usize::MAX))
        );
        let all = editing_entries(&[], &facts());
        let ids: BTreeSet<_> = all.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids.len(), all.len());
        for id in [
            "play-local",
            "play-sound",
            "apply-environment",
            "apply-save-parcel",
            "gesture-active",
            "about-landmark",
            "copy-landmark-slurl",
            "show-landmark-on-map",
            "detach",
            "attach:1",
            "attach:31",
            "replace-outfit",
            "upload:4",
            "restore",
            "purge",
            "empty-trash",
            "favorite-add",
            "favorite-remove",
            "find-similar",
            "find-similar-name",
            "find-similar-creator",
            "find-similar-type",
            "find-similar-folder",
        ] {
            assert!(ids.contains(id), "missing editor option {id}");
        }
        let targets: Vec<_> = inv.items.keys().chain(inv.folders.keys()).copied().collect();
        for worn in [false, true] {
            let mut live_facts = facts();
            if worn {
                live_facts.worn.extend(inv.items.keys().copied());
                live_facts.active_gestures.extend(inv.items.keys().copied());
            }
            for &target in &targets {
                for multi in [false, true] {
                    let mut st = InventoryUi::default();
                    if multi {
                        st.selection.extend([target, Uuid::from_u128(8100)]);
                    }
                    let live = build(&inv, target, &st, &prefs, &live_facts);
                    for entry in &live.entries {
                        assert!(
                            ids.contains(entry.id.as_str()),
                            "missing {} for {target}, worn={worn}, multi={multi}",
                            entry.id
                        );
                    }
                }
            }
        }
    }
    #[test]
    fn unavailable_editor_options_keep_shared_placements_and_only_live_commands_get_bindings() {
        use super::super::menu_layout::{HIDDEN, Layout};
        let inv = inventory();
        let st = InventoryUi::default();
        let facts = facts();
        let prefs = InventoryPreferences::default();
        let texture = build(&inv, Uuid::from_u128(8104), &st, &prefs, &facts);
        let editing = editing_entries(&texture.entries, &facts);
        let disabled = editing.iter().find(|e| e.id == "play-local").unwrap();
        assert!(!disabled.enabled && matches!(disabled.kind, Kind::Action(usize::MAX)));
        for current in texture.entries.iter().filter(|e| matches!(e.kind, Kind::Action(_))) {
            let editor = editing.iter().find(|e| e.id == current.id).unwrap();
            // Favorite has both Add and Remove children in the complete editor.
            if current.id != "favorite" {
                assert!(matches!((&current.kind, &editor.kind), (Kind::Action(a), Kind::Action(b)) if a == b));
            }
        }
        let mut layout = Layout::default();
        assert!(layout.move_entry(&editing, "play-local", "top", None, Some(2)));
        assert!(layout.move_entry(&editing, "detach", HIDDEN, None, None));
        let saved = serde_json::to_string(&layout).unwrap();
        let layout: Layout = serde_json::from_str(&saved).unwrap();
        assert!(
            !layout
                .resolve(&texture.entries)
                .values()
                .flatten()
                .any(|e| e.id == "play-local" || e.id == "detach")
        );
        let animation = build(&inv, Uuid::from_u128(8101), &st, &prefs, &facts);
        let resolved = layout.resolve(&animation.entries);
        assert_eq!(layout.icon_slots("top", &resolved["top"])[2].as_deref(), Some("play-local"));
        let mut worn = facts;
        worn.worn.insert(Uuid::from_u128(8100));
        let object = build(&inv, Uuid::from_u128(8100), &st, &prefs, &worn);
        assert!(layout.resolve(&object.entries)[HIDDEN].iter().any(|e| e.id == "detach"));
    }
    #[test]
    fn every_type_has_consistent_icon_cells_but_only_wearables_have_attachment_controls() {
        let inv = inventory();
        let st = InventoryUi::default();
        let prefs = InventoryPreferences::default();
        let facts = facts();
        for (number, attaches, points) in [
            (8100, true, true),
            (8111, true, false),
            (8112, true, false),
            (8101, false, false),
            (8102, false, false),
            (8103, false, false),
            (8104, false, false),
            (8105, false, false),
            (8106, false, false),
            (8107, false, false),
            (8108, false, false),
            (8000, true, false),
            (8001, false, false),
        ] {
            let c = build(&inv, Uuid::from_u128(number), &st, &prefs, &facts);
            assert_eq!(c.entries.iter().any(|e| e.id == "attachments"), attaches, "{number}");
            assert_eq!(c.entries.iter().any(|e| e.id == "attach-hud"), points, "{number}");
            for (id, slot) in [
                ("new", 0),
                ("copy", 4),
                ("cut", 5),
                ("paste", 6),
                ("favorite", 7),
                (LOCK, 0),
                ("delete", 7),
            ] {
                assert_eq!(c.entries.iter().find(|e| e.id == id).unwrap().slot, Some(slot), "{number}: {id}");
            }
            assert_eq!(c.entries.iter().find(|e| e.id == LOCK).unwrap().zone, "bottom");
            assert_eq!(c.entries.iter().find(|e| e.id == "delete").unwrap().zone, "bottom");
            let cids: BTreeSet<_> = c.entries.iter().map(|e| e.id.as_str()).collect();
            assert_eq!(cids.len(), c.entries.len(), "duplicate identity {number}");
        }
    }
    #[test]
    fn the_menus_new_folder_and_create_folder_from_selection_open_its_name() {
        // menu_create_inventory_item asks for the rename (setNeedsAutoRename);
        // a folder made from the selection is named in place
        // (`context::submit_named`). Both through the menu's command (#5375)
        let item = Uuid::from_u128(8104);
        for key in ["new-folder", "group-selection"] {
            let mut inv = inventory();
            let mut st = InventoryUi::default();
            st.selection.insert(item);
            st.selected = Some(item);
            let (mut prefs, facts) = (InventoryPreferences::default(), facts());
            let mut menu = build(&inv, item, &st, &prefs, &facts);
            let entry = menu.entries.iter().find(|entry| entry.id == key).expect(key);
            assert!(entry.enabled, "{key}");
            let Kind::Action(index) = entry.kind else {
                panic!("{key} is an action")
            };
            let mut command = menu.commands[index].take();
            let mut actions = Vec::new();
            let ctx = egui::Context::default();
            crate::ui::login::test_output(ctx.run_ui(egui::RawInput::default(), |ui| {
                let command = command.take().expect("its command, run once");
                execute(command, ui, &inv, &mut st, &mut prefs, &facts, &mut actions);
            }));
            let Ok([InvAction::Edit(change)]) = <[InvAction; 1]>::try_from(actions) else {
                panic!("{key}: one inventory change");
            };
            // what `App::submit_inventory_edit` and `inventory_result` do
            let rename = st.take_new_folder(&change);
            st.expect_created(&change, None, rename);
            let agent = inv.owner;
            let reply = rules::demo_mutate(&mut inv, agent, change).expect("the demo applies the change");
            st.finish_created(&inv, &reply.created);
            let id = st.selected.expect("the new folder is selected");
            assert!(inv.folders.contains_key(&id), "{key}: a folder");
            assert_eq!(st.rename.as_ref().map(|r| r.id), Some(id), "{key}: its name opens for editing");
            if key == "group-selection" {
                assert_eq!(inv.items.get(&item).map(|it| it.parent), Some(id), "the selection moved into it");
            }
        }
    }
    #[test]
    fn creation_on_an_item_uses_its_actual_parent_and_library_commands_remain_disabled_after_moving() {
        let mut inv = inventory();
        let id = Uuid::from_u128(8104);
        let parent = inv.items[&id].parent;
        for target in [id, parent] {
            let c = build(&inv, target, &InventoryUi::default(), &InventoryPreferences::default(), &facts());
            let entry = c.entries.iter().find(|e| e.id == "new-folder").unwrap();
            let Kind::Action(index) = entry.kind else { panic!() };
            assert!(matches!(c.commands[index], Some(Command::Folder(to)) if to == parent));
            assert!(entry.enabled);
        }
        inv.items.get_mut(&id).unwrap().parent = inv.lib_root;
        let c = build(&inv, id, &InventoryUi::default(), &InventoryPreferences::default(), &facts());
        let new = c.entries.iter().find(|e| e.id == "new-folder").unwrap();
        assert!(!new.enabled);
        let mut layout = super::super::menu_layout::Layout::default();
        layout.move_entry(&c.entries, "new-folder", TEXT, None, None);
        assert!(
            !layout.resolve(&c.entries)[TEXT]
                .iter()
                .find(|e| e.id == "new-folder")
                .unwrap()
                .enabled
        );
    }
    /// #4735: LLFolderBridge::addOpenFolderMenuOptions offers "Open" in a
    /// single folder list only (the Legacy-style window of "Open in a new
    /// window" outside a search, Aurora's explorer), never in the tree of a
    /// "Show in a new window" window or the main tree; the two new-window
    /// rows run their own command.
    #[test]
    fn open_is_offered_only_where_one_folder_is_listed_flat() {
        let inv = inventory();
        let folder = Uuid::from_u128(8001);
        assert!(inv.folders.contains_key(&folder));
        let prefs = InventoryPreferences::default();
        let menu = |st: &InventoryUi| build(&inv, folder, st, &prefs, &facts());
        let has_open = |st: &InventoryUi| menu(st).entries.iter().any(|e| e.id == "open-current");
        let aurora = |layout| {
            Some(super::super::aurora::Frame {
                layout,
                rights: prefs.rights,
                columns: prefs.explorer,
                explorer: false,
            })
        };
        let tree = InventoryUi {
            scope: Uuid::from_u128(8000),
            ..Default::default()
        };
        assert!(!has_open(&InventoryUi::default()), "the main tree");
        assert!(!has_open(&tree), "the tree of Show in a new window");
        let single = InventoryUi {
            single_folder: Some(super::super::single_folder::Nav::at(Uuid::from_u128(8000))),
            ..Default::default()
        };
        assert!(has_open(&single), "the Legacy-style single folder window");
        let searching = InventoryUi {
            search: "hood".into(),
            ..InventoryUi {
                single_folder: single.single_folder.clone(),
                ..Default::default()
            }
        };
        assert!(!has_open(&searching), "its search results are a tree");
        let medium = InventoryUi {
            aurora: aurora(super::super::aurora::Layout::Medium),
            ..Default::default()
        };
        assert!(has_open(&medium), "Aurora's explorer");
        let compact = InventoryUi {
            aurora: aurora(super::super::aurora::Layout::Compact),
            ..Default::default()
        };
        assert!(!has_open(&compact), "Aurora's tree");
        let c = menu(&tree);
        let command = |key: &str| {
            c.entries.iter().find(|e| e.id == key).and_then(|e| match &e.kind {
                Kind::Action(index) => c.commands.get(*index).and_then(Option::as_ref),
                _ => None,
            })
        };
        assert!(matches!(command("show-window"), Some(Command::ShowWindow(id)) if *id == folder));
        assert!(matches!(command("open-window"), Some(Command::OpenWindow(id)) if *id == folder));
    }
    #[test]
    fn trash_has_exactly_its_five_commands_and_the_separator_precedes_reload() {
        let mut inv = inventory();
        let trash = rules::system(&inv, 14).unwrap();
        inv.folders.get_mut(&trash).unwrap().state = FetchState::Fetched;
        let c = build(&inv, trash, &InventoryUi::default(), &InventoryPreferences::default(), &facts());
        let root: Vec<_> = c.entries.iter().filter(|e| e.zone == TEXT).map(|e| e.id.as_str()).collect();
        assert_eq!(
            root,
            [
                "empty-trash",
                "image",
                "separator:folder-navigation",
                "reload",
                "show-window",
                "open-window"
            ]
        );
        assert!(c.entries.iter().filter(|e| e.zone == "top").all(|e| e.id == "new" && !e.enabled));
        assert_eq!(
            c.entries
                .iter()
                .filter(|e| e.zone == "bottom")
                .map(|e| e.id.as_str())
                .collect::<Vec<_>>(),
            [LOCK]
        );
    }
    #[test]
    fn all_item_types_share_one_layout_while_live_commands_stay_specific_and_settings_survive_reload() {
        let mut inv = inventory();
        let texture = Uuid::from_u128(8104);
        let mut photo = inv.items[&texture].clone();
        photo.id = Uuid::new_v4();
        photo.inv_type = 15;
        let photo_id = photo.id;
        inv.add_items(vec![photo]);
        assert_eq!(scope(&inv, texture), "shared");
        assert_eq!(scope(&inv, photo_id), "shared");
        assert_eq!(scope(&inv, Uuid::from_u128(8000)), "shared");
        assert_eq!(scope(&inv, inv.lib_root), "shared");
        let mut link = inv.items[&texture].clone();
        link.id = Uuid::new_v4();
        link.asset_type = 24;
        link.asset_id = Uuid::nil();
        let link_id = link.id;
        inv.add_items(vec![link]);
        assert_eq!(scope(&inv, link_id), "shared");
        assert!(
            !build(&inv, link_id, &InventoryUi::default(), &InventoryPreferences::default(), &facts())
                .entries
                .iter()
                .any(|e| e.id == "attachments")
        );
        let mut settings = crate::settings::Settings::default();
        let profile = settings.inventory.context_menus.profiles.entry("shared".into()).or_default();
        profile.locked = true;
        profile.open.insert("organize".into(), true);
        profile.layout.create_group(&[], "Shared tools", Direction::Horizontal, None);
        let saved = serde_json::to_string(&settings).unwrap();
        let reopened: crate::settings::Settings = serde_json::from_str(&saved).unwrap();
        assert_eq!(reopened.inventory.context_menus, settings.inventory.context_menus);
        assert!(!reopened.inventory.context_menus.profiles.contains_key("type:photo"));
    }

    fn lockable_folder(id: Uuid, parent: Uuid) -> crate::world::inventory::Folder {
        crate::world::inventory::Folder {
            info: aurora_net::inventory::InvFolder {
                id,
                parent,
                name: format!("Folder {id}"),
                type_default: -1,
                version: 1,
                ..Default::default()
            },
            children: Vec::new(),
            items: Vec::new(),
            state: crate::world::inventory::FetchState::Fetched,
            library: false,
        }
    }

    fn run_protect(ctx: &egui::Context, inv: &Inventory, state: &mut InventoryUi, prefs: &mut InventoryPreferences) {
        let mut actions = Vec::new();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            let mut catalog = build(inv, state.selected.unwrap_or(Uuid::nil()), state, prefs, &facts());
            let entry = catalog.entries.iter().find(|e| e.id == "protect-folder").expect("protect-folder");
            assert!(entry.enabled);
            let Kind::Action(index) = entry.kind else { panic!("action entry") };
            let command = catalog.commands[index].take().expect("command");
            execute(command, ui, inv, state, prefs, &facts(), &mut actions);
        });
        output.textures_delta.clear();
    }

    #[test]
    fn protect_toggles_every_selected_lockable_folder() {
        let mut inv = Inventory::default();
        let a = Uuid::from_u128(9_001);
        let b = Uuid::from_u128(9_002);
        inv.folders.insert(a, lockable_folder(a, inv.root));
        inv.folders.insert(b, lockable_folder(b, inv.root));
        let mut prefs = InventoryPreferences::default();
        let mut state = InventoryUi {
            selected: Some(a),
            selection: HashSet::from([a, b]),
            ..Default::default()
        };
        let ctx = egui::Context::default();

        // Every selected lockable folder is locked, like the Legacy Viewer's
        // LLInventoryAction::doToSelected (indra/newview/llinventoryfunctions.cpp).
        run_protect(&ctx, &inv, &mut state, &mut prefs);
        assert!(prefs.protected.contains(&a) && prefs.protected.contains(&b));
        let catalog = build(&inv, a, &state, &prefs, &facts());
        let entry = catalog.entries.iter().find(|e| e.id == "protect-folder").unwrap();
        assert_eq!(entry.label, aurora_i18n::tr!("ui-inventory-context-unlock"));

        run_protect(&ctx, &inv, &mut state, &mut prefs);
        assert!(!prefs.protected.contains(&a) && !prefs.protected.contains(&b));
    }

    #[test]
    fn protect_mixed_selection_locks_all_then_unlocks_all() {
        let mut inv = Inventory::default();
        let a = Uuid::from_u128(9_011);
        let b = Uuid::from_u128(9_012);
        inv.folders.insert(a, lockable_folder(a, inv.root));
        inv.folders.insert(b, lockable_folder(b, inv.root));
        let mut prefs = InventoryPreferences::default();
        prefs.protected.insert(a);
        let mut state = InventoryUi {
            selected: Some(a),
            selection: HashSet::from([a, b]),
            ..Default::default()
        };
        let ctx = egui::Context::default();

        run_protect(&ctx, &inv, &mut state, &mut prefs);
        assert!(prefs.protected.contains(&a) && prefs.protected.contains(&b), "mixed -> lock all");

        run_protect(&ctx, &inv, &mut state, &mut prefs);
        assert!(!prefs.protected.contains(&a) && !prefs.protected.contains(&b));
    }

    #[test]
    fn protect_ignores_non_lockable_selection_members() {
        let mut inv = inventory();
        let folder = Uuid::from_u128(9_021);
        inv.folders.insert(folder, lockable_folder(folder, inv.root));
        let item = Uuid::from_u128(8100);
        let system_folder = Uuid::from_u128(8002);
        let library_folder = Uuid::from_u128(9_022);
        inv.add_folders(
            vec![aurora_net::inventory::InvFolder {
                id: library_folder,
                parent: inv.lib_root,
                type_default: -1,
                ..Default::default()
            }],
            true,
        );
        let mut prefs = InventoryPreferences::default();
        let mut state = InventoryUi {
            selected: Some(folder),
            selection: HashSet::from([folder, item, system_folder, library_folder]),
            ..Default::default()
        };
        let ctx = egui::Context::default();

        run_protect(&ctx, &inv, &mut state, &mut prefs);
        assert!(prefs.protected.contains(&folder));
        assert!(!prefs.protected.contains(&item));
        assert!(!prefs.protected.contains(&system_folder));
        assert!(!prefs.protected.contains(&library_folder));
    }
}
