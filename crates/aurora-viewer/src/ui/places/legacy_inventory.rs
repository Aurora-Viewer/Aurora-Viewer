// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/llavataractions.cpp, newview/llinventoryfunctions.cpp,
//   newview/llpanellandmarks.cpp, newview/llpanelplaces.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kitty Barnett (RLVa:KB, sharing under @share)
//   [Firestorm] newview/llinventorybridge.cpp, newview/llviewerinventory.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Inventory commands of the Legacy Places tabs and of a landmark's profile.
//! Follows LLLandmarksPanel::canItemBeModified, onClipboardAction and
//! onCustomAction ("share", "move_to_landmarks", "move_to_favorites",
//! indra/newview/llpanellandmarks.cpp), LLAvatarActions::shareWithAvatars
//! (indra/newview/llavataractions.cpp) and
//! LLPanelPlaces::onOverflowMenuItemClicked ("delete", "add_to_favbar",
//! indra/newview/llpanelplaces.cpp), originally LGPL 2.1.

use super::{FOLDER_FAVORITES, FOLDER_LANDMARKS, Sel, TAB_FAVORITES, TAB_LANDMARKS, system_folder};
use crate::ui::inventory::{self, Facts, InvAction, InventoryPreferences, InventoryUi};
use crate::world::inventory::{FetchState, Inventory, actions as rules};
use uuid::Uuid;

pub struct Env<'a> {
    pub state: &'a InventoryUi,
    pub prefs: &'a InventoryPreferences,
    pub facts: &'a dyn Fn() -> &'a Facts,
}

/// Where a target may be: the folder of a tab, or anywhere in the agent's
/// inventory for the landmark a profile shows.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Scope {
    Tab(usize),
    Inventory,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Target {
    scope: Scope,
    sel: Sel,
}

impl Target {
    pub(super) fn new(tab: usize, sel: Option<Sel>) -> Option<Self> {
        Some(Self {
            scope: Scope::Tab(tab),
            sel: sel?,
        })
    }

    /// The landmark of a place profile.
    pub(crate) fn landmark(item: Uuid) -> Self {
        Self {
            scope: Scope::Inventory,
            sel: Sel::Item(item),
        }
    }

    fn root(self, inv: &Inventory) -> Option<Uuid> {
        let kind = match self.scope {
            Scope::Tab(TAB_LANDMARKS) => FOLDER_LANDMARKS,
            Scope::Tab(TAB_FAVORITES) => FOLDER_FAVORITES,
            Scope::Tab(_) => return None,
            Scope::Inventory => return Some(inv.root),
        };
        system_folder(inv, kind)
    }

    /// Work on the selected inventory entry, not the resolved landmark asset
    /// or a link's original. A selection left behind by a move is invalid.
    pub(super) fn id(self, inv: &Inventory) -> Option<Uuid> {
        let root = self.root(inv)?;
        let id = match self.sel {
            Sel::Folder(id) if self.scope == Scope::Tab(TAB_LANDMARKS) && inv.folders.contains_key(&id) => id,
            Sel::Item(id) if crate::world::landmarks::inventory_item(inv, id).is_some() => id,
            _ => return None,
        };
        (id != root && rules::under(inv, id, root) && !rules::library(inv, id) && !rules::in_type(inv, id, 14)).then_some(id)
    }

    pub(super) fn destination(self, inv: &Inventory) -> Option<Uuid> {
        let id = self.id(inv)?;
        match self.sel {
            Sel::Folder(_) => Some(id),
            Sel::Item(_) => rules::parent(inv, id),
            Sel::History(_) => None,
        }
    }

    /// What "Add to Favorites Bar" copies: a landmark the agent has, or one
    /// of the Library, as copy_inventory_item takes both
    /// (indra/newview/llviewerinventory.cpp).
    fn favorite_source(self, inv: &Inventory) -> Option<Uuid> {
        self.id(inv).or(match self.sel {
            Sel::Item(id) if self.scope == Scope::Inventory && rules::library(inv, id) => {
                crate::world::landmarks::inventory_item(inv, id).map(|_| id)
            }
            _ => None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Command {
    Cut,
    Copy,
    Paste,
    Rename,
    Delete,
    Share,
    MoveToLandmarks,
    MoveToFavorites,
    AddFavorite,
}

#[derive(Debug)]
pub(crate) enum Action {
    Cut,
    Copy,
    Paste(Option<String>),
    Rename(String),
    Delete,
    /// "share": the resident picker, then the inventory's own confirmation.
    Share,
    /// "move_to_landmarks" / "move_to_favorites".
    MoveToLandmarks,
    MoveToFavorites,
    /// "add_to_favbar": a copy in Favorites, the landmark stays.
    AddFavorite,
}

impl Action {
    fn command(&self) -> Command {
        match self {
            Self::Cut => Command::Cut,
            Self::Copy => Command::Copy,
            Self::Paste(_) => Command::Paste,
            Self::Rename(_) => Command::Rename,
            Self::Delete => Command::Delete,
            Self::Share => Command::Share,
            Self::MoveToLandmarks => Command::MoveToLandmarks,
            Self::MoveToFavorites => Command::MoveToFavorites,
            Self::AddFavorite => Command::AddFavorite,
        }
    }
}

#[derive(Debug)]
pub struct Request {
    pub(super) target: Target,
    pub(super) action: Action,
}

impl Request {
    /// An action on the landmark of a place profile.
    pub(crate) fn landmark(item: Uuid, action: Action) -> Self {
        Self {
            target: Target::landmark(item),
            action,
        }
    }

    /// "Delete": the profile that asked closes with its landmark
    /// (onBackButtonClicked).
    pub(crate) fn is_delete(&self) -> bool {
        matches!(self.action, Action::Delete)
    }

    /// A favourite comes of it: the bar marks the new one.
    pub(crate) fn adds_favorite(&self) -> bool {
        matches!(self.action, Action::AddFavorite | Action::MoveToFavorites)
    }
}

/// The copy "Add to Favorites Bar" asks for, if it may be made. Stricter than
/// LLPanelPlaces::onOverflowMenuItemClicked, which always copies: a landmark
/// already in Favorites is not copied there again, nor a no-copy one, which
/// the server would refuse. Off until the content of Favorites is known.
fn favorite_copy(inv: &Inventory, id: Uuid) -> Option<aurora_net::inventory::operations::Mutation> {
    let to = system_folder(inv, FOLDER_FAVORITES).filter(|to| rules::destination(inv, *to))?;
    let asset = crate::world::landmarks::inventory_item(inv, id)?.asset_id;
    let favorites = inv.folders.get(&to).filter(|f| f.state == FetchState::Fetched)?;
    let known = favorites.items.iter().any(|item| {
        *item == id || !asset.is_nil() && crate::world::landmarks::inventory_item(inv, *item).is_some_and(|it| it.asset_id == asset)
    });
    if known || rules::under(inv, id, to) {
        return None;
    }
    rules::copy_tree(inv, id, to).ok()
}

impl Env<'_> {
    /// change_item_parent (indra/newview/llinventoryfunctions.cpp) into the
    /// Landmarks or Favorites folder. Stricter than Firestorm: the locks of a
    /// cut apply (protected entries, RLVa's folder locks).
    fn move_to(&self, inv: &Inventory, id: Uuid, kind: i32) -> Option<aurora_net::inventory::operations::Mutation> {
        let to = system_folder(inv, kind).filter(|to| rules::parent(inv, id) != Some(*to))?;
        if !rules::relocatable(inv, id, &self.prefs.protected) || !(self.facts)().rlva.removable(inv, id) {
            return None;
        }
        rules::move_selection(inv, &[id], to, &self.prefs.protected, &(self.facts)().worn).ok()
    }

    pub(crate) fn enabled(&self, inv: &Inventory, target: Target, command: Command) -> bool {
        if !self.state.external_edit_ready() {
            return false;
        }
        if command == Command::AddFavorite {
            return target.favorite_source(inv).is_some_and(|id| favorite_copy(inv, id).is_some());
        }
        let Some(id) = target.id(inv) else { return false };
        match command {
            Command::Cut => rules::relocatable(inv, id, &self.prefs.protected) && (self.facts)().rlva.removable(inv, id),
            Command::Copy => inventory::clipboard_copy_allowed(inv, &[id]),
            Command::Paste => target.destination(inv).is_some_and(|to| {
                // LLFolderBridge::perform_pasteFromClipboard skips non-landmarks
                // when pasting into Favorites. Aurora deliberately rejects the
                // entire mixed clipboard instead of performing a partial paste.
                (system_folder(inv, FOLDER_FAVORITES) != Some(to)
                    || self
                        .state
                        .clipboard
                        .iter()
                        .all(|id| crate::world::landmarks::inventory_item(inv, *id).is_some()))
                    && (!self.state.cut || self.state.clipboard.iter().all(|id| (self.facts)().rlva.removable(inv, *id)))
                    && inventory::clipboard_paste_allowed(inv, self.state, to, self.prefs, (self.facts)())
            }),
            Command::Rename => rules::renameable(inv, id),
            Command::Delete => can_delete(inv, self.state, self.prefs, (self.facts)(), &[id]),
            // LLLandmarksPanel::canItemBeModified ("share"):
            // LLInvFVBridge::canShare. Firestorm opens nothing but a notice
            // when RLVa's @share leaves nobody to give to
            // (LLAvatarActions::shareWithAvatars): greyed here
            Command::Share => !(self.facts)().share_blocked && rules::offer(inv, id, &(self.facts)().worn).is_ok(),
            Command::MoveToLandmarks => self.move_to(inv, id, FOLDER_LANDMARKS).is_some(),
            Command::MoveToFavorites => self.move_to(inv, id, FOLDER_FAVORITES).is_some(),
            // (answered above: the Library's landmarks have no `id`)
            Command::AddFavorite => false,
        }
    }
}

/// The app dispatches the same inventory actions as the inventory window,
/// including pending mutations, cut consumption, confirmation and Undo.
pub(crate) fn execute(
    ctx: &egui::Context,
    inv: &Inventory,
    state: &mut InventoryUi,
    prefs: &InventoryPreferences,
    facts: &Facts,
    request: Request,
) -> Vec<InvAction> {
    let mut actions = Vec::new();
    let env = Env {
        state,
        prefs,
        facts: &|| facts,
    };
    if !env.enabled(inv, request.target, request.action.command()) {
        return actions;
    }
    if matches!(request.action, Action::AddFavorite) {
        let copy = request.target.favorite_source(inv).and_then(|id| favorite_copy(inv, id));
        actions.extend(copy.map(InvAction::Edit));
        return actions;
    }
    let Some(id) = request.target.id(inv) else { return actions };
    match request.action {
        action @ (Action::Cut | Action::Copy) => {
            inventory::clipboard_offer(
                ctx,
                inv,
                state,
                vec![id],
                matches!(action, Action::Cut),
                &prefs.protected,
                &facts.rlva,
            );
        }
        Action::Paste(text) => {
            if text.as_ref().is_none_or(|text| inventory::clipboard_holds_marker(state, text))
                && let Some(to) = request.target.destination(inv)
            {
                state.message.clear();
                inventory::clipboard_paste(inv, to, false, state, prefs, facts, &mut actions);
                if !state.message.is_empty() {
                    actions.push(InvAction::Notice(state.message.clone()));
                }
            }
        }
        Action::Rename(name) => {
            match rules::clean_name(&name).and_then(|name| {
                if name == rules::name(inv, id) {
                    Ok(None)
                } else {
                    rules::patch(inv, id, aurora_llsd::llsd_map! { "name" => name }).map(Some)
                }
            }) {
                Ok(Some(change)) => actions.push(InvAction::Edit(change)),
                Ok(None) => {}
                Err(reason) => actions.push(InvAction::Notice(reason)),
            }
        }
        Action::Delete => actions = delete(inv, state, prefs, facts, vec![id]),
        Action::Share => state.open_share(vec![id]),
        Action::MoveToLandmarks => actions.extend(env.move_to(inv, id, FOLDER_LANDMARKS).map(InvAction::Edit)),
        Action::MoveToFavorites => actions.extend(env.move_to(inv, id, FOLDER_FAVORITES).map(InvAction::Edit)),
        Action::AddFavorite => {}
    }
    actions
}

/// Whether Delete may be asked for `ids` now, as the inventory window
/// greys it out (protected folders, RLVa's locks, worn items).
pub(crate) fn can_delete(inv: &Inventory, state: &InventoryUi, prefs: &InventoryPreferences, facts: &Facts, ids: &[Uuid]) -> bool {
    state.external_edit_ready() && rules::system(inv, 14).is_some() && inventory::delete_allowed(inv, ids, prefs, facts)
}

/// Delete asked from either look of Places: the inventory's own question
/// and rules (LLLandmarksPanel::onClipboardAction runs its "delete" action),
/// and a word about why when it is refused.
pub(crate) fn delete(
    inv: &Inventory,
    state: &mut InventoryUi,
    prefs: &InventoryPreferences,
    facts: &Facts,
    ids: Vec<Uuid>,
) -> Vec<InvAction> {
    if !state.external_edit_ready() {
        return vec![InvAction::Notice(
            aurora_i18n::tr!("ui-inventory-wait-for-the-current-change-to-finish").into(),
        )];
    }
    if !can_delete(inv, state, prefs, facts, &ids) {
        return vec![InvAction::Notice(
            aurora_i18n::tr!("world-inventory-actions-the-selection-contains-a-protected-system-or-worn-item").into(),
        )];
    }
    let mut actions = Vec::new();
    state.message.clear();
    inventory::delete_confirm_or_run_from_places(inv, state, prefs, facts, &mut actions, ids);
    if !state.message.is_empty() {
        actions.push(InvAction::Notice(state.message.clone()));
    }
    actions
}

fn focus_id() -> egui::Id {
    egui::Id::unique("legacy_places_inventory_focus")
}

pub(super) fn request_focus(ctx: &egui::Context) {
    ctx.memory_mut(|m| m.request_focus(focus_id()));
}

pub(super) fn release_focus(ctx: &egui::Context) {
    ctx.memory_mut(|m| m.surrender_focus(focus_id()));
}

pub(super) fn list_focus(ui: &mut egui::Ui, rect: egui::Rect) {
    let response = ui.interact(rect, focus_id(), egui::Sense::click());
    let leaving = ui.input(|i| {
        i.pointer.any_pressed() && i.pointer.interact_pos().is_none_or(|pos| !rect.contains(pos))
            || i.key_pressed(egui::Key::Tab)
            || i.key_pressed(egui::Key::Escape)
    });
    if leaving && response.has_focus() {
        release_focus(ui.ctx());
    } else if response.clicked() {
        request_focus(ui.ctx());
    }
}

fn focused(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.has_focus(focus_id())) && !ctx.text_edit_focused() && !egui::Popup::is_any_open(ctx)
}

/// The focused Places list owns these keys, not the world or another floater.
pub(crate) fn keeps_chord(ctx: &egui::Context, code: winit::keyboard::KeyCode, ctrl: bool, shift: bool, alt: bool) -> bool {
    use winit::keyboard::KeyCode;
    focused(ctx)
        && (code == KeyCode::Delete
            || cfg!(target_os = "macos") && code == KeyCode::Backspace
            || !shift
                && !alt
                && if ctrl {
                    matches!(code, KeyCode::KeyC | KeyCode::KeyX | KeyCode::KeyV)
                } else {
                    code == KeyCode::F2
                })
}

pub(super) fn shortcut(ui: &mut egui::Ui) -> Option<Shortcut> {
    if !ui.is_enabled() || !focused(ui.ctx()) || !ui.memory(|m| m.allows_interaction(ui.layer_id())) {
        return None;
    }
    ui.input_mut(|i| {
        let mut result = None;
        let shift_cut = i.modifiers.shift && !i.modifiers.command;
        i.events.retain(|event| {
            let action = match event {
                egui::Event::Copy => Shortcut::Action(Action::Copy),
                // Shift+Delete may be translated to Cut on Windows. Places
                // never permanently purges anything.
                egui::Event::Cut if shift_cut => return false,
                egui::Event::Cut => Shortcut::Action(Action::Cut),
                egui::Event::Paste(text) => Shortcut::Action(Action::Paste(Some(text.clone()))),
                egui::Event::Key {
                    key,
                    pressed: true,
                    repeat,
                    modifiers,
                    ..
                } if *key == egui::Key::F2 || *key == egui::Key::Delete || cfg!(target_os = "macos") && *key == egui::Key::Backspace => {
                    if *repeat || !modifiers.is_none() {
                        return false;
                    }
                    if *key == egui::Key::F2 {
                        Shortcut::Rename
                    } else {
                        Shortcut::Action(Action::Delete)
                    }
                }
                _ => return true,
            };
            if result.is_none() {
                result = Some(action);
            }
            false
        });
        result
    })
}

pub(super) enum Shortcut {
    Rename,
    Action(Action),
}
