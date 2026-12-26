//! The menu entries of a desktop file manager, as customizable as the rest:
//! "Copy path" and "Show in folder" on an entry, and the menu of the
//! explorer's empty space (Windows Explorer's and Dolphin's background
//! menu): View, Sort by, Select all, Invert selection, Undo and Redo
//! (`world::inventory::undo`), with the folder's own New, Paste, Paste as
//! link, Reload and Properties. On a folder, "Open in new tab"
//! (`aurora::tabs`); in the split view, Copy and Move to the other pane, as
//! Dolphin's "Copy to Other View" and "Move to Other View". Aurora
//! difference:
//! the Legacy Viewer's single folder mode has no menu on its empty space
//! and no path to copy.

use super::super::view::ExplorerView;
use super::*;

pub(in super::super) enum ExplorerCommand {
    View(ExplorerView),
    ByDate(bool),
    FoldersByName,
    SystemFirst,
    SelectAll,
    Invert,
    CopyPath(Uuid),
    ShowInFolder(Uuid),
    /// A folder in or out of the column's Quick access.
    Pin(Uuid, bool),
    /// A folder in a new tab, shown.
    OpenTab(Uuid),
    /// The selection to the other pane's folder: copied (true) or moved.
    ToOtherPane(Vec<Uuid>, bool),
}

/// The entries of the folder's menu that its empty space keeps (with the
/// whole New group); everything else acts on the folder itself.
const BACKGROUND_KEEPS: &[&str] = &["new", "paste", "paste-link", "reload", "properties", "show-window"];

/// Whether the empty space's menu keeps `entry`.
pub(super) fn kept_in_background(entry: &Entry) -> bool {
    entry.is_separator()
        || entry.kind == Kind::Lock
        || entry.zone == children("new")
        || entry.zone == children("explorer-view")
        || entry.zone == children("explorer-sort")
        || BACKGROUND_KEEPS.contains(&entry.id.as_str())
        || BACKGROUND_ADDS.contains(&entry.id.as_str())
}

/// New as a labelled "New ▸" among the text entries, opening at its side
/// as View and Sort do, as Explorer's and Dolphin's "New" (the "+" of the
/// icon bar was easy to miss): the empty space's menu and, in Aurora's
/// window, every entry's. It goes first among the entries the menu layout
/// has not ranked, so after the ranked ones; the menu editor moves it.
pub(super) fn new_first(entries: &mut Vec<Entry>) {
    let Some(at) = entries.iter().position(|e| e.id == "new" && e.zone == "top") else {
        return;
    };
    let mut new = entries.remove(at);
    new.zone = TEXT.into();
    new.slot = None;
    let first_text = entries.iter().position(|e| e.zone == TEXT).unwrap_or(entries.len());
    entries.insert(first_text, new);
}

/// The entries only the empty space's menu shows (and the editor).
const BACKGROUND_ADDS: &[&str] = &["explorer-view", "explorer-sort", "select-all", "invert-selection", "undo", "redo"];

fn check(c: &mut Catalog, id: &str, on: bool) {
    if !c.editing
        && let Some(entry) = c.entries.iter_mut().rev().find(|e| e.id == id)
    {
        entry.checked = Some(on);
    }
}

pub(super) fn build(
    c: &mut Catalog,
    inv: &Inventory,
    id: Uuid,
    st: &InventoryUi,
    prefs: &InventoryPreferences,
    facts: &Facts,
    all: bool,
    background: bool,
) {
    let single = st.selected_ids(id).len() == 1;
    if all || !background {
        // greyed out when no typed path opens the folder alone
        // (asked every frame while open: an item's needs only a path to
        // its folder)
        let copyable = single
            && match copy_path_folder(inv, id) {
                Some(folder) if folder == id => copy_path(inv, st, id).is_some(),
                Some(folder) => super::super::aurora::has_path(inv, copy_path_base(inv, st), folder),
                None => false,
            };
        c.add(
            "copy-path",
            TEXT,
            "copy-filled",
            aurora_i18n::tr!("inventory-copy-path"),
            copyable,
            Command::Explorer(ExplorerCommand::CopyPath(id)),
        );
        // from a search, a filter or a shortcut such as Recent: its folder
        let elsewhere = st.result_view() || st.tab != 0;
        if all || (elsewhere && single && id != inv.root) {
            c.add(
                "show-in-folder",
                TEXT,
                "folder-open-filled",
                aurora_i18n::tr!("inventory-show-in-folder"),
                single && rules::parent(inv, id).is_some_and(|p| inv.folders.contains_key(&p)),
                Command::Explorer(ExplorerCommand::ShowInFolder(id)),
            );
        }
        // pinning: a folder in the column's Quick access
        // only where the column shows Quick access (Aurora's window)
        if all || (single && inv.folders.contains_key(&id) && st.aurora.is_some()) {
            let pinned = prefs.pinned.contains(&id);
            c.add(
                "pin",
                TEXT,
                if pinned { "pinned-filled" } else { "pin-filled" },
                if pinned {
                    aurora_i18n::tr!("inventory-unpin")
                } else {
                    aurora_i18n::tr!("inventory-pin")
                },
                single && id != inv.root,
                Command::Explorer(ExplorerCommand::Pin(id, !pinned)),
            );
        }
        // the explorer's tabs, where it shows them
        if all
            || (single
                && inv.folders.contains_key(&id)
                && st
                    .aurora
                    .is_some_and(|f| f.layout != super::super::aurora::Layout::Compact || st.other_pane.is_some()))
        {
            c.add(
                "open-tab",
                TEXT,
                "app-window-filled",
                aurora_i18n::tr!("inventory-open-in-new-tab"),
                single && st.tabs.len() < super::super::aurora::tabs::LIMIT,
                Command::Explorer(ExplorerCommand::OpenTab(id)),
            );
        }
        // the split view: the other pane's folder, as a drop there would
        let other = st.other_pane.filter(|folder| inv.folders.contains_key(folder));
        if all || other.is_some() {
            let ids = st.selected_ids(id);
            let to = other.unwrap_or_default();
            let allowed = other.is_some() && !ids.contains(&to) && ids.iter().all(|id| rules::parent(inv, *id) != Some(to));
            // greyed when the drop's own plan refuses (a no-copy item's
            // copy, a protected or worn entry's move), as the drag shows
            let would = |mode| allowed && !all && super::super::drag::would_drop(inv, &ids, to, mode, prefs, facts);
            let (copy, moves) = (would(super::super::drag::DropMode::Copy), would(super::super::drag::DropMode::Move));
            c.add(
                "copy-to-pane",
                TEXT,
                "copy-filled",
                aurora_i18n::tr!("inventory-copy-to-other-pane"),
                copy,
                Command::Explorer(ExplorerCommand::ToOtherPane(ids.clone(), true)),
            );
            c.add(
                "move-to-pane",
                TEXT,
                "arrow-right",
                aurora_i18n::tr!("inventory-move-to-other-pane"),
                moves,
                Command::Explorer(ExplorerCommand::ToOtherPane(ids, false)),
            );
        }
    }
    if !(all || background) {
        return;
    }
    c.divider("explorer-view", TEXT);
    let view = c.group(
        "explorer-view",
        TEXT,
        "layout-grid-filled",
        aurora_i18n::tr!("inventory-view-menu"),
        true,
        Direction::Horizontal,
        false,
    );
    for (key, icon, label, mode) in [
        (
            "view-list",
            "list-filled",
            aurora_i18n::tr!("inventory-view-list"),
            ExplorerView::List,
        ),
        (
            "view-gallery",
            "layout-grid-filled",
            aurora_i18n::tr!("inventory-view-gallery"),
            ExplorerView::Gallery,
        ),
        (
            "view-combination",
            "layout-board-split-filled",
            aurora_i18n::tr!("inventory-view-combination"),
            ExplorerView::Combination,
        ),
        (
            "view-compact",
            "columns-3-filled",
            aurora_i18n::tr!("inventory-view-compact"),
            ExplorerView::Compact,
        ),
        (
            "view-tiles",
            "layout-cards-filled",
            aurora_i18n::tr!("inventory-view-tiles"),
            ExplorerView::Tiles,
        ),
    ] {
        c.add(key, &view, icon, label, true, Command::Explorer(ExplorerCommand::View(mode)));
        check(c, key, prefs.view_in(st.browse) == mode);
    }
    let sort = c.group(
        "explorer-sort",
        TEXT,
        "arrows-sort",
        aurora_i18n::tr!("inventory-sort-menu"),
        true,
        Direction::Horizontal,
        false,
    );
    c.add(
        "sort-name",
        &sort,
        "sort-ascending-letters",
        aurora_i18n::tr!("common-by-name"),
        true,
        Command::Explorer(ExplorerCommand::ByDate(false)),
    );
    check(c, "sort-name", !prefs.sort.by_date && prefs.sort.column.is_none());
    c.add(
        "sort-date",
        &sort,
        "calendar-filled",
        aurora_i18n::tr!("ui-inventory-controls-newest-first"),
        true,
        Command::Explorer(ExplorerCommand::ByDate(true)),
    );
    check(c, "sort-date", prefs.sort.by_date && prefs.sort.column.is_none());
    c.divider("sort-folders", &sort);
    c.add(
        "sort-folders-by-name",
        &sort,
        "folder-filled",
        aurora_i18n::tr!("ui-inventory-controls-folders-always-by-name"),
        true,
        Command::Explorer(ExplorerCommand::FoldersByName),
    );
    check(c, "sort-folders-by-name", prefs.sort.folders_by_name);
    c.add(
        "sort-system-first",
        &sort,
        "folder-filled",
        aurora_i18n::tr!("ui-inventory-controls-system-folders-first"),
        true,
        Command::Explorer(ExplorerCommand::SystemFirst),
    );
    check(c, "sort-system-first", prefs.sort.system_first);
    c.divider("explorer-select", TEXT);
    c.add(
        "select-all",
        TEXT,
        "select-all",
        aurora_i18n::tr!("common-select-all"),
        true,
        Command::Explorer(ExplorerCommand::SelectAll),
    );
    c.add(
        "invert-selection",
        TEXT,
        "square-check-filled",
        aurora_i18n::tr!("inventory-invert-selection"),
        true,
        Command::Explorer(ExplorerCommand::Invert),
    );
    // Explorer's Undo / Redo, the step named ("Undo move of 3 items");
    // the history is the session's (`world::inventory::undo`)
    c.divider("explorer-history", TEXT);
    let busy = inv.undo.busy() || st.pending.is_some();
    for (key, icon, undo, step) in [
        ("undo", "arrow-back-up", true, inv.undo.shown(inv, true)),
        ("redo", "arrow-forward-up", false, inv.undo.shown(inv, false)),
    ] {
        let label = match (step, c.editing) {
            (Some(step), false) if undo => aurora_i18n::tr!("inventory-undo-step", what = step.what()),
            (Some(step), false) => aurora_i18n::tr!("inventory-redo-step", what = step.what()),
            _ if undo => aurora_i18n::tr!("inventory-undo").to_owned(),
            _ => aurora_i18n::tr!("inventory-redo").to_owned(),
        };
        c.add(
            key,
            TEXT,
            icon,
            &label,
            step.is_some() && !busy,
            Command::Invoke(InvAction::History { undo, named: true }),
        );
    }
}

/// The folder whose path Copy Path writes: the entry itself, or an item's
/// folder (the item's name is added after it).
fn copy_path_folder(inv: &Inventory, id: Uuid) -> Option<Uuid> {
    if inv.folders.contains_key(&id) {
        Some(id)
    } else {
        rules::parent(inv, id)
    }
}

/// Where this window's paths start: its scope, or the inventory root.
fn copy_path_base(inv: &Inventory, st: &InventoryUi) -> Uuid {
    if st.scope.is_nil() { inv.root } else { st.scope }
}

/// Copy Path's text for an entry from this window. A folder's only when
/// Enter opens it with that text. An item's is its folder's path and its
/// name, written out as text: the path field opens no item, so the item
/// keeps it even where that folder path leads elsewhere.
fn copy_path(inv: &Inventory, st: &InventoryUi, id: Uuid) -> Option<String> {
    let base = copy_path_base(inv, st);
    let folder = copy_path_folder(inv, id)?;
    if folder == id {
        return super::super::aurora::copied_path(inv, base, folder);
    }
    let mut path = super::super::aurora::path_text(inv, base, folder);
    if path.is_empty() {
        // a folder outside this window's scope has no path from here
        return None;
    }
    path.push(super::super::aurora::PATH_SEPARATOR);
    path.push_str(&rules::name(inv, id));
    Some(path)
}

pub(super) fn execute(
    command: ExplorerCommand,
    ui: &egui::Ui,
    inv: &Inventory,
    st: &mut InventoryUi,
    prefs: &mut InventoryPreferences,
    facts: &Facts,
    actions: &mut Vec<InvAction>,
) {
    match command {
        ExplorerCommand::View(view) => prefs.set_view_in(st.browse, view),
        ExplorerCommand::ByDate(by_date) => prefs.sort.set_by_date(by_date),
        ExplorerCommand::FoldersByName => prefs.sort.folders_by_name = !prefs.sort.folders_by_name,
        ExplorerCommand::SystemFirst => prefs.sort.system_first = !prefs.sort.system_first,
        ExplorerCommand::SelectAll => super::super::select_keys::select_all(st),
        ExplorerCommand::Invert => super::super::select_keys::invert(st),
        ExplorerCommand::CopyPath(id) => {
            if let Some(path) = copy_path(inv, st, id) {
                ui.ctx().copy_text(path);
            }
        }
        ExplorerCommand::ShowInFolder(id) => st.show_original(inv, id),
        ExplorerCommand::Pin(id, pin) => {
            prefs.pinned.retain(|pinned| *pinned != id);
            if pin {
                prefs.pinned.push(id);
            }
        }
        ExplorerCommand::OpenTab(id) => {
            super::super::aurora::tabs::open(st, prefs, id, true);
        }
        ExplorerCommand::ToOtherPane(ids, copy) => {
            if let Some(to) = st.other_pane.filter(|folder| inv.folders.contains_key(folder)) {
                let mode = if copy {
                    super::super::drag::DropMode::Copy
                } else {
                    super::super::drag::DropMode::Move
                };
                super::super::drag::drop_cargo(inv, &ids, to, mode, st, prefs, facts, actions);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::inventory::{FetchState, Folder};

    fn folder(inv: &mut Inventory, id: u128, parent: u128, name: &str) -> Uuid {
        let id = Uuid::from_u128(id);
        let parent = Uuid::from_u128(parent);
        inv.folders.insert(
            id,
            Folder {
                info: aurora_net::inventory::InvFolder {
                    id,
                    parent,
                    name: name.into(),
                    type_default: -1,
                    ..Default::default()
                },
                children: Vec::new(),
                items: Vec::new(),
                state: FetchState::Fetched,
                library: false,
            },
        );
        if let Some(p) = inv.folders.get_mut(&parent) {
            p.children.push(id);
        }
        id
    }

    #[test]
    fn an_item_keeps_its_copy_path_where_its_folder_path_leads_elsewhere() {
        let mut inv = Inventory::default();
        inv.root = folder(&mut inv, 1, 0, "My Inventory");
        folder(&mut inv, 2, 1, "Clothing");
        let shirts = folder(&mut inv, 3, 2, "Shirts");
        let tee = Uuid::from_u128(9);
        inv.items.insert(
            tee,
            aurora_net::inventory::InvItem {
                id: tee,
                parent: shirts,
                name: "Tee".into(),
                ..Default::default()
            },
        );
        inv.folders.get_mut(&shirts).unwrap().items.push(tee);
        let st = InventoryUi::default();
        assert_eq!(copy_path(&inv, &st, shirts).as_deref(), Some("~/Clothing/Shirts"));
        assert_eq!(copy_path(&inv, &st, tee).as_deref(), Some("~/Clothing/Shirts/Tee"));
        // a root folder named like the whole path takes the folder's text:
        // the folder copies nothing, the item still writes its path out
        folder(&mut inv, 4, 1, "Clothing/Shirts");
        // as a fetched folder does, so the cached answer is not reused
        inv.generation += 1;
        assert_eq!(copy_path(&inv, &st, shirts), None);
        assert_eq!(copy_path(&inv, &st, tee).as_deref(), Some("~/Clothing/Shirts/Tee"));
        // a window scoped elsewhere has no path to the item's folder
        let elsewhere = InventoryUi {
            scope: Uuid::from_u128(4),
            ..Default::default()
        };
        assert_eq!(copy_path(&inv, &elsewhere, tee), None);
    }
}
