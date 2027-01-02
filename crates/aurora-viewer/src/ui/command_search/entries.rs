//! What the command palette lists besides the settings: the entries of the
//! main menus (the toolbar's own commands are in the wolf menu), the pages of
//! Preferences, the landmarks and the environments. The menus list their entries themselves
//! (`toolbar::commands::scope`), so a command keeps its own rules and runs
//! through its own handler.

use super::kinds::Kind;
use super::rank::Text;
use super::{Action, Sources};
use crate::theme::Palette;
use crate::ui::bars::{self, BarAction, StatusInfo};
use crate::ui::environment::EnvAction;
use crate::ui::options::Page;
use crate::ui::search_words;
use crate::ui::toolbar::commands;
use crate::ui::{Panels, toolbar};
use crate::world::env_select::{SettingsCatalog, SettingsKind};
use crate::world::landmarks::SavedPlace;
use aurora_i18n::tr;
use std::collections::HashMap;
use std::sync::{Arc, mpsc};

/// What choosing an entry does.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Run {
    /// The entry of a main menu, by its id.
    Menu(String),
    Act(Action),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Entry {
    /// What names it in every language, for the usage.
    pub key: String,
    pub name: String,
    pub place: String,
    pub icon: String,
    pub text: Text,
    pub run: Run,
    pub enabled: bool,
    pub checked: Option<bool>,
    /// Its shortcut, as the menus write it.
    pub keys: String,
    /// The item it was read from, for an environment. Never written out.
    pub item: Option<uuid::Uuid>,
}

impl Entry {
    /// The tab it is under.
    pub(super) fn kind(&self) -> Kind {
        match &self.run {
            Run::Act(Action::Teleport { .. } | Action::ShowOnMap(_)) => Kind::Places,
            Run::Act(Action::Environment(_)) => Kind::Inventory,
            _ => Kind::Settings,
        }
    }

    pub(super) fn new(key: String, icon: &str, name: &str, place: &str, run: Run) -> Self {
        Self {
            text: Text::new(name, place, ""),
            key,
            name: name.to_owned(),
            place: place.to_owned(),
            icon: icon.to_owned(),
            run,
            enabled: true,
            checked: None,
            keys: String::new(),
            item: None,
        }
    }

    /// A page of Preferences or one of its tabs, found by the other names
    /// of its name too.
    fn page(key: String, page: Page, tab: usize, name: &str, place: &str) -> Self {
        let mut entry = Self::new(key, page.icon(), name, place, Run::Act(Action::Preferences(page, tab)));
        entry.text = entry.text.also(search_words::label_keywords("page-keywords", name));
        entry
    }
}

/// Log Out, by the end of its id.
const LOG_OUT: &str = "/ui-bars-log-out";

/// Set home to here, by the end of its id.
const SET_HOME: &str = "/world-set-home-here";

/// Commands that change at once how others see the avatar, where it lives or
/// the whole interface, without a window that asks; by the end of their ids.
const ACTS: [&str; 17] = [
    "/ui-bars-invisible",
    "/common-do-not-disturb",
    "/ui-bars-auto-reply",
    "/ui-bars-online-status/non_friends",
    "/ui-bars-online-status/friendship",
    "/ui-bars-online-status/invites",
    "/ui-bars-online-status/teleports",
    "/ui-bars-ad-hoc-conferences/ignore",
    "/interface_item",
    "/immersive_item",
    "/ui-bars-immersive-hide-tags",
    "/world-hide-particles",
    SET_HOME,
    "/ui-context-reset-skeleton",
    "/ui-context-reset-skeleton-and-animations",
    "/avatar-health-undeform",
    "/god-mode-request",
];

impl Entry {
    /// It ends the session: until its whole name is typed it comes after
    /// whatever else fits, so that "log" and Enter does not ask to leave.
    pub(super) fn leaves(&self) -> bool {
        matches!(&self.run, Run::Menu(id) if id.ends_with(LOG_OUT))
    }

    /// It changes something at once that is not seen in the palette ([`ACTS`]).
    pub(super) fn acts(&self) -> bool {
        matches!(&self.run, Run::Menu(id) if ACTS.iter().any(|act| id.ends_with(act)))
    }

    /// What it asks in its row before it runs: the home there was before is
    /// lost.
    pub(super) fn asks(&self) -> Option<&'static str> {
        matches!(&self.run, Run::Menu(id) if id.ends_with(SET_HOME)).then(|| tr!("command-search-asks-home"))
    }

    /// A command right in a menu, or a page of Preferences and not one of its
    /// tabs. The menus Advanced and Vehicles are for the few who look there.
    pub(super) fn is_main(&self) -> bool {
        let deep = self.place.contains(" › ");
        match &self.run {
            Run::Menu(_) => !deep && self.place != tr!("common-advanced") && self.place != tr!("vehicle-menu"),
            Run::Act(act) => !deep && matches!(act, Action::Preferences(..)),
        }
    }

    /// A switch of Rendering types, which takes the ground or every avatar
    /// away: it comes after whatever else fits and is never lit by itself,
    /// so that its menu's name or "avatars" and Enter hides nothing.
    pub(super) fn hides(&self) -> bool {
        let menu = tr!("render-types-menu");
        matches!(self.run, Run::Menu(_)) && self.place.split(" › ").any(|part| part == menu)
    }
}

/// What a command is called, without what its menu writes behind it: "…" when
/// it opens a window, its key ("Mouselook (M)").
pub(crate) fn called(label: &str) -> &str {
    let label = label.trim();
    let name = label.trim_end_matches(['…', '.']);
    let name = match name.strip_suffix([')', '）']).and_then(|open| open.rfind(['(', '（'])) {
        Some(at) => &name[..at],
        None => name,
    }
    .trim_end();
    if name.is_empty() { label } else { name }
}

fn hidden(ui: &mut egui::Ui) -> egui::Ui {
    ui.new_child(egui::UiBuilder::new().id_salt("command_search_menus").invisible())
}

/// The commands as they are now: the menus' entries and the pages of
/// Preferences.
pub(super) fn commands(ui: &mut egui::Ui, p: &Palette, panels: &mut Panels, status: &StatusInfo<'_>) -> Vec<Entry> {
    let mut out = menus(ui, p, panels, status);
    let preferences = tr!("common-preferences");
    for page in Page::ALL {
        out.push(Entry::page(format!("page:{}", page.key()), page, 0, page.name(), preferences));
        let tabs = page.tabs();
        if tabs.len() > 1 {
            let place = format!("{preferences} › {}", page.name());
            for (index, tab) in tabs.iter().enumerate() {
                let key = format!("page:{}.{index}", page.key());
                out.push(Entry::page(key, page, index, tab, &place));
            }
        }
    }
    out
}

/// What the environments and the landmarks are listed from, with what a
/// restriction or the grid leaves of them.
struct Stock {
    can_teleport: bool,
    can_show_map: bool,
    places: Vec<SavedPlace>,
    environments: SettingsCatalog,
}

/// The entries of the inventory: its environments and landmarks. Listed
/// again when they change only, and away from the frame when there are many
/// (a resident may keep thousands of landmarks).
#[derive(Default)]
pub(super) struct Saved {
    pub entries: Arc<[Entry]>,
    rules: Rules,
    /// What `entries` was listed from.
    mark: Option<u64>,
    pending: Option<(u64, mpsc::Receiver<Arc<[Entry]>>)>,
    /// Where the landmarks were when they were last looked at: another
    /// list of them is another place in memory.
    places: (usize, usize),
}

/// Which of them may be listed, what may be done with them, and the words
/// they are written with.
#[derive(Clone, Copy, Default, PartialEq, Hash)]
struct Rules {
    /// The interface's catalogue (`aurora_i18n::changes`): where an entry
    /// lives is written in its language.
    words: u64,
    places: bool,
    teleport: bool,
    map: bool,
    environments: bool,
}

/// Up to this many are listed at once, on the frame.
const FEW_SAVED: usize = 200;

impl Saved {
    /// Something may have come since the last look: the list a thread makes,
    /// or other landmarks. Asked on every frame, where `refresh` may read
    /// every name.
    pub(super) fn stirs(&self, sources: &Sources<'_>) -> bool {
        self.pending.is_some() || self.places != whereabouts(sources.places)
    }

    /// Follows the inventory; true when the entries changed.
    pub(super) fn refresh(&mut self, ctx: &egui::Context, status: &StatusInfo<'_>, sources: &Sources<'_>) -> bool {
        let rules = Rules {
            words: aurora_i18n::changes(),
            places: !status.location_hidden,
            teleport: sources.can_teleport,
            map: sources.can_show_map,
            environments: sources.environments.is_some(),
        };
        let mut changed = false;
        if rules != self.rules {
            // a restriction came: nothing it hides stays until the new list,
            // nor a word of the language just left
            self.rules = rules;
            self.entries = Arc::default();
            self.mark = None;
            self.pending = None;
            changed = true;
        }
        if let Some((mark, list)) = &self.pending {
            match list.try_recv() {
                Ok(entries) => {
                    self.mark = Some(*mark);
                    self.entries = entries;
                    self.pending = None;
                    changed = true;
                }
                Err(mpsc::TryRecvError::Empty) => return changed,
                Err(mpsc::TryRecvError::Disconnected) => self.pending = None,
            }
        }
        self.places = whereabouts(sources.places);
        let places = if rules.places { sources.places } else { &[] };
        let mark = mark(places, sources.environments);
        if self.mark == Some(mark) {
            return changed;
        }
        let stock = Stock {
            can_teleport: rules.teleport,
            can_show_map: rules.map,
            places: places.to_vec(),
            environments: sources.environments.cloned().unwrap_or_default(),
        };
        let environments = &stock.environments;
        if places.len() + environments.sky.len() + environments.water.len() + environments.day.len() <= FEW_SAVED {
            self.mark = Some(mark);
            self.entries = stock.entries().into();
            return true;
        }
        let (send, list) = mpsc::channel();
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new().name("aurora-command-search".into()).spawn(move || {
            // (nobody waits any more: the palette's list changed meanwhile)
            let _ = send.send(stock.entries().into());
            ctx.request_repaint();
        });
        match spawned {
            Ok(_) => self.pending = Some((mark, list)),
            Err(e) => {
                log::warn!("command search: the landmarks and environments are not listed: {e}");
                self.mark = Some(mark);
            }
        }
        changed
    }
}

fn whereabouts(places: &[SavedPlace]) -> (usize, usize) {
    (places.as_ptr() as usize, places.len())
}

/// The key of something kept in the inventory. The usage writes the keys to
/// a file, where no asset id may stand: this one is always the same for an
/// asset and does not lead back to it.
fn kept_key(what: &str, asset: uuid::Uuid) -> String {
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(format!("{what}:{asset}").as_bytes());
    let short: String = hash[..16].iter().map(|b| format!("{b:02x}")).collect();
    format!("{what}:{short}")
}

/// The same number, the same landmarks and environments.
fn mark(places: &[SavedPlace], environments: Option<&SettingsCatalog>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut mark = std::hash::DefaultHasher::new();
    for place in places {
        (place.asset, place.favorite, &place.name, &place.folders).hash(&mut mark);
    }
    for (n, list) in environments.iter().flat_map(|c| [&c.sky, &c.water, &c.day]).enumerate() {
        for choice in list {
            (n, choice.item, choice.asset, &choice.name).hash(&mut mark);
        }
    }
    mark.finish()
}

impl Stock {
    fn entries(&self) -> Vec<Entry> {
        let mut out = Vec::new();
        for (kind, place, icon) in [
            (SettingsKind::Sky, tr!("ui-environment-sky-environment"), "sun-filled"),
            (SettingsKind::Water, tr!("ui-environment-water-environment"), "droplet-filled"),
            (SettingsKind::Day, tr!("extra-day-night"), "sunset-2-filled"),
        ] {
            for choice in self.environments.list(kind) {
                let run = Run::Act(Action::Environment(EnvAction::Pick(kind, choice.asset)));
                let mut entry = Entry::new(kept_key("environment", choice.asset), icon, &choice.name, place, run);
                entry.item = Some(choice.item);
                out.push(entry);
            }
        }
        self.places(&mut out);
        out
    }

    fn places(&self, out: &mut Vec<Entry>) {
        let under = |head: &str, folders: &str| {
            if folders.is_empty() {
                head.to_owned()
            } else {
                format!("{head} › {folders}")
            }
        };
        for place in &self.places {
            let (head, icon) = if place.favorite {
                (tr!("common-favorites"), "star-filled")
            } else {
                (tr!("common-landmarks"), "map-pin-filled")
            };
            let teleport = Action::Teleport {
                asset: place.asset,
                name: place.name.clone(),
            };
            let mut entry = Entry::new(
                kept_key("place", place.asset),
                icon,
                &place.name,
                &under(head, &place.folders),
                Run::Act(teleport),
            );
            entry.enabled = self.can_teleport;
            out.push(entry);
            if self.can_show_map {
                out.push(Entry::new(
                    kept_key("map", place.asset),
                    "map",
                    &place.name,
                    &under(tr!("common-show-on-map"), &place.folders),
                    Run::Act(Action::ShowOnMap(place.asset)),
                ));
            }
        }
    }
}

/// The entries of the main menus, with the sub-menus they are in: the other
/// names of those find what they hold, as in the menus' own search.
fn menus(ui: &mut egui::Ui, p: &Palette, panels: &mut Panels, status: &StatusInfo<'_>) -> Vec<Entry> {
    let mut child = hidden(ui);
    let mut action = BarAction::None;
    let catalogue = commands::scope(&mut child, None, |ui| {
        bars::main_menus(ui, p, panels, status, &mut action, true);
    });
    // where each sub-menu is, with its other names and those of the ones above
    let mut paths: HashMap<&str, (String, Vec<String>)> = HashMap::new();
    let mut out = Vec::new();
    for entry in catalogue.entries.iter().filter(|e| !e.info && !e.separator) {
        let name = toolbar::label(&entry.button);
        // (a sub-menu is listed before what it holds)
        let (above, mut around) = paths.get(entry.parent.as_str()).cloned().unwrap_or_default();
        let names = search_words::keywords("menu-keywords", commands::key(&entry.button.command));
        if entry.group {
            let path = if above.is_empty() {
                name.to_owned()
            } else {
                format!("{above} › {name}")
            };
            around.extend(names);
            paths.insert(&entry.button.command, (path, around));
            continue;
        }
        out.push(Entry {
            text: Text::new(name, &above, &entry.keys)
                .called(called(name))
                .also(names)
                .within(&around),
            key: entry.button.command.clone(),
            name: name.to_owned(),
            place: above,
            icon: entry.button.icon.clone(),
            run: Run::Menu(entry.button.command.clone()),
            enabled: entry.enabled,
            checked: entry.checked,
            keys: entry.keys.clone(),
            item: None,
        });
    }
    out
}

/// Carries out `run`: through the menu's own handler for one of its
/// entries, which checks again whether it may.
pub(super) fn run(
    ui: &mut egui::Ui,
    p: &Palette,
    panels: &mut Panels,
    status: &StatusInfo<'_>,
    run: Run,
    bar: &mut BarAction,
    action: &mut Option<Action>,
) {
    match run {
        Run::Menu(id) => {
            let mut child = hidden(ui);
            commands::scope(&mut child, Some(id), |ui| bars::main_menus(ui, p, panels, status, bar, true));
        }
        Run::Act(act) => *action = Some(act),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What was listed in one language is not shown in the next: where a
    /// landmark lives is written with the entry.
    #[test]
    fn the_saved_entries_are_written_again_in_a_new_language() {
        let places = [SavedPlace {
            name: "Harbour".to_owned(),
            asset: uuid::Uuid::from_u128(1),
            favorite: false,
            folders: String::new(),
        }];
        let sources = Sources {
            places: &places,
            can_teleport: true,
            ..Default::default()
        };
        let status = crate::ui::bars::islands::tests::status(false, false);
        let ctx = egui::Context::default();
        let mut saved = Saved::default();
        assert!(saved.refresh(&ctx, &status, &sources));
        let head = tr!("common-landmarks");
        assert_eq!(saved.entries[0].place, head);
        // (the tests share one language: the count of its changes is put
        // back instead, over an entry of another one)
        let mut other = saved.entries.to_vec();
        other[0].place = "Landmarks of another language".to_owned();
        saved.entries = other.into();
        saved.rules.words = saved.rules.words.wrapping_sub(1);
        // a list on its way was started in the language just left
        let (_send, list) = mpsc::channel();
        saved.pending = Some((0, list));
        assert!(saved.refresh(&ctx, &status, &sources));
        assert_eq!(saved.entries[0].place, head);
        assert!(saved.pending.is_none());
    }
}
