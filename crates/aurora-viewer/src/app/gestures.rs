// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloaternearbychat.cpp, newview/fsnearbychathub.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
//   newview/llappviewer.cpp, newview/llappviewer.h,
//   newview/llfloatergesture.cpp, newview/llfloatergesture.h,
//   newview/llgesturemgr.cpp, newview/llgesturemgr.h,
//   newview/llpreviewgesture.cpp, newview/llpreviewgesture.h,
//   newview/llviewermessage.cpp
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Nicky Dasmijn (ND, command lines in gestures) and
//     PanteraPolnocy (FS:PP, gestures switch)
//   newview/rlvactions.cpp, newview/rlvactions.h
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
//   [Second Life viewer] newview/llvoavatar.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Gesture lifecycle and routing; no I/O or network waits on the frame thread.
mod disk;

use super::App;
use crate::gestures::{Effect, Entry, Manager};
use crate::ui::gestures::{Action, GesturesUi};
use crate::world::inventory::{FetchState, actions as rules};
use aurora_assets::gesture::{ANIM_STOP, Gesture, Step};
use aurora_net::inventory::operations::{Mutation, Operation};
use aurora_net::{ChatType, NetCommand};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;
use uuid::Uuid;

#[derive(Default)]
pub(super) struct State {
    pub manager: Manager,
    pub ui: GesturesUi,
    pub new_editor: bool,
    pending: BTreeMap<Uuid, Load>,
    saves: BTreeMap<Uuid, Save>,
    cof: BTreeSet<Uuid>,
    generation: Option<u64>,
    scan_generation: Option<u64>,
    demo_seeded: bool,
    demo_played: bool,
    missing_items: BTreeSet<Uuid>,
    known_items: BTreeSet<Uuid>,
    /// Our voice's gesticulation step (#3476).
    voice: crate::gestures::voice_level::VoiceGesticulation,
    disk: disk::Disk,
    /// `update_gestures` has asked for the items of the gestures active at
    /// login: only then may their loads finish and leave `pending`.
    items_asked: bool,
}

/// Loads nobody waits for (the Gestures window's list, the active gestures
/// at login) under way at once, on the disk or on the network.
const BACKGROUND_LOADS: usize = 32;

/// How far a load is: the disk cache first, then the network.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
enum Stage {
    #[default]
    Queued,
    Reading,
    /// Not in the disk cache.
    Missed,
    Requested,
}

#[derive(Default)]
struct Load {
    asset: Uuid,
    open: bool,
    play: bool,
    active: Option<bool>,
    stage: Stage,
    /// Requested ahead of the background loads.
    hurried: bool,
    /// Network answers still to come: a failure waits for the last one.
    in_flight: u8,
    /// When the resident opened or played it, for the log.
    asked: Option<Instant>,
    inform: bool,
    /// The resident asked for it (open, play, their own activation), unlike
    /// the window's background loads, the login restore and outfit changes.
    user: bool,
}
struct Save {
    item: Uuid,
    definition: Gesture,
    description: String,
    data: Vec<u8>,
    metadata: bool,
}

impl Load {
    /// The resident waits for it, like the loads the Second Life viewer asks
    /// for with `high_priority = true`: LLPreviewGesture::loadAsset
    /// (indra/newview/llpreviewgesture.cpp) and
    /// LLGestureMgr::activateGestureWithAsset (indra/newview/llgesturemgr.cpp).
    /// Those of login, which it asks for the same way, only go before the
    /// window's list, which it does not load at all.
    fn urgent(&self) -> bool {
        self.user
    }
}

impl State {
    /// Move loads on from a stage to the next: those the resident waits for,
    /// all of them, then the active gestures, then the window's list.
    fn advance(&mut self, from: Stage, to: Stage) -> Vec<(Uuid, Uuid, bool)> {
        let busy = self.pending.values().filter(|load| load.stage == to && !load.urgent()).count();
        let mut room = BACKGROUND_LOADS.saturating_sub(busy);
        let mut ready: Vec<_> = self.pending.iter_mut().filter(|(_, load)| load.stage == from).collect();
        ready.sort_by_key(|(_, load)| (!load.urgent(), load.active != Some(true)));
        let mut moved = Vec::new();
        for (item, load) in ready {
            let urgent = load.urgent();
            if !urgent {
                if room == 0 {
                    break;
                }
                room -= 1;
            }
            load.stage = to;
            moved.push((*item, load.asset, urgent));
        }
        moved
    }

    /// The loads to ask the network for, and whether each goes ahead of the
    /// others. One already requested for the list that the resident now
    /// opens or plays is asked again, ahead: its first request may still be
    /// waiting behind the list's, and the first gesture received is used.
    fn next_requests(&mut self) -> Vec<(Uuid, Uuid, bool)> {
        let mut requests: Vec<_> = self
            .pending
            .iter()
            .filter(|(_, load)| load.stage == Stage::Requested && load.urgent() && !load.hurried)
            .map(|(item, load)| (*item, load.asset, true))
            .collect();
        requests.extend(self.advance(Stage::Missed, Stage::Requested));
        for (item, _, urgent) in &requests {
            if let Some(load) = self.pending.get_mut(item) {
                load.hurried |= urgent;
                load.in_flight += 1;
            }
        }
        requests
    }

    /// Whether a download that failed leaves another of the same gesture on
    /// its way, which may still bring it.
    fn failed_early(&mut self, item: Uuid, asset: Uuid) -> bool {
        let Some(load) = self.pending.get_mut(&item).filter(|load| load.asset == asset) else {
            return false;
        };
        load.in_flight = load.in_flight.saturating_sub(1);
        load.in_flight > 0
    }

    /// The disk cache does not have it: the network is next.
    fn disk_missed(&mut self, item: Uuid, asset: Uuid) {
        if let Some(load) = self.pending.get_mut(&item)
            && load.asset == asset
            && load.stage == Stage::Reading
        {
            load.stage = Stage::Missed;
        }
    }

    fn queue_load(&mut self, item: Uuid, asset: Uuid, open: bool, play: bool, active: Option<bool>, inform: bool) {
        let load = self.pending.entry(item).or_insert_with(|| Load {
            asset,
            ..Default::default()
        });
        if load.asset != asset {
            *load = Load {
                asset,
                ..Default::default()
            };
        }
        load.open |= open;
        load.play |= play;
        load.user |= open || play;
        if (open || play) && load.asked.is_none() {
            load.asked = Some(Instant::now());
        }
        if active.is_some() {
            load.active = active;
            load.inform = inform;
        }
        // Like mActive[item] = NULL in LLGestureMgr: activation is visible and
        // cancellable immediately, before the asset arrives.
        if active == Some(true) && self.manager.active.insert(item) {
            self.manager.changed();
        }
    }

    fn cancel_load(&mut self, item: Uuid) -> bool {
        if let Some(load) = self.pending.get_mut(&item) {
            load.active = Some(false);
            load.play = false;
        }
        self.manager.active.remove(&item)
    }

    /// LLGestureMgr::onLoadComplete: a gesture that cannot be read is logged
    /// and left out alone ("Unable to load gesture"); its row says why. The
    /// window's message names it only for a load the resident started.
    fn load_failed(&mut self, item: Uuid, asset: Uuid, name: &str, user: bool, error: String) {
        log::warn!("gesture {item} \"{name}\" (asset {asset}) not loaded: {error}");
        if user {
            self.ui.message = aurora_i18n::tr!("gesture-load-failed-named", name = name, reason = error.as_str());
        }
        if let Some(editor) = self.ui.editors.get_mut(&item) {
            editor.message.clone_from(&error);
        }
        self.ui.failed.insert((item, asset), error);
        self.manager.active.remove(&item);
    }

    fn waits_for(&self, item: Uuid, asset: Uuid) -> bool {
        self.pending.get(&item).is_some_and(|load| load.asset == asset)
    }

    fn take_load(&mut self, item: Uuid, asset: Uuid) -> Option<Load> {
        if !self.waits_for(item, asset) {
            return None;
        }
        self.pending.remove(&item)
    }
    fn unavailable(&mut self, inv: &crate::world::inventory::Inventory) -> Vec<Uuid> {
        self.known_items
            .extend(self.manager.active.iter().filter(|id| inv.items.contains_key(id)).copied());
        self.manager
            .active
            .iter()
            .filter(|id| rules::in_type(inv, **id, 14) || (self.known_items.contains(id) && !inv.items.contains_key(id)))
            .copied()
            .collect()
    }
}

impl App {
    pub(super) fn restore_gestures(&mut self, raw: &aurora_llsd::Llsd) {
        if let aurora_llsd::Llsd::Array(values) = &raw["gestures"] {
            for value in values {
                let (item, asset) = (value["item_id"].as_uuid(), value["asset_id"].as_uuid());
                if !item.is_nil() && !asset.is_nil() {
                    self.gesture_state.manager.active.insert(item);
                    self.gesture_state.pending.insert(
                        item,
                        Load {
                            asset,
                            active: Some(true),
                            ..Default::default()
                        },
                    );
                }
            }
        }
        self.world.active_gestures.clone_from(&self.gesture_state.manager.active);
    }

    fn gesture_request(&mut self, id: Uuid, open: bool, play: bool, active: Option<bool>, inform: bool) {
        let Some(id) = rules::original(&self.world.inventory, id) else {
            return;
        };
        let Some(it) = self.world.inventory.items.get(&id) else {
            return;
        };
        if it.asset_type != 21 {
            return;
        }
        let asset = it.asset_id;
        self.gesture_state.known_items.insert(id);
        if open {
            self.gesture_state.ui.open(&self.world.inventory, id);
        }
        if self.gesture_state.manager.entries.get(&id).is_some_and(|e| e.asset == asset) {
            if open
                && let Some(definition) = self.gesture_state.manager.entries.get(&id).map(|e| e.definition.clone())
                && let Some(editor) = self.gesture_state.ui.editors.get_mut(&id)
                && editor.definition.is_none()
            {
                editor.loaded(definition);
            }
            if let Some(on) = active {
                self.gesture_active(id, on, inform);
            }
            if play {
                self.gesture_play(id, None);
            }
            return;
        }
        self.gesture_state.ui.failed.remove(&(id, asset));
        self.gesture_state.queue_load(id, asset, open, play, active, inform);
        self.world.active_gestures.clone_from(&self.gesture_state.manager.active);
        if asset.is_nil() {
            self.gesture_loaded(id, asset, Ok(Gesture::default()));
        }
    }

    pub(super) fn gesture_loaded(&mut self, item: Uuid, asset: Uuid, result: Result<Gesture, String>) {
        let Some(load) = self.gesture_state.take_load(item, asset) else {
            return;
        };
        if self.gesture_state.known_items.contains(&item) && !self.world.inventory.items.contains_key(&item) {
            return;
        }
        if self.world.inventory.items.get(&item).is_some_and(|it| it.asset_id != asset) {
            return;
        }
        self.gesture_state.manager.changed();
        match result {
            Ok(definition) => {
                if let Some(asked) = load.asked {
                    let source = if load.stage == Stage::Requested {
                        "downloaded"
                    } else {
                        "disk cache"
                    };
                    log::info!(
                        "gesture {item}: ready {} ms after it was asked for ({source})",
                        asked.elapsed().as_millis()
                    );
                }
                if load.open
                    && let Some(editor) = self.gesture_state.ui.editors.get_mut(&item)
                    && editor.definition.is_none()
                {
                    editor.loaded(definition.clone());
                }
                self.gesture_state.manager.entries.insert(item, Entry { asset, definition });
                if let Some(active) = load.active {
                    self.gesture_active(item, active, false);
                    if active && load.inform && !asset.is_nil() {
                        self.send(NetCommand::SetGestureActive { item, asset, active: true });
                    }
                }
                if load.play {
                    self.gesture_play(item, None);
                }
            }
            Err(error) => {
                let name = self.world.inventory.items.get(&item).map_or("", |it| it.name.as_str());
                self.gesture_state.load_failed(item, asset, name, load.user, error);
                self.world.active_gestures.clone_from(&self.gesture_state.manager.active);
            }
        }
    }

    /// The network's answer: kept on disk as it came, for the next sessions.
    /// One that nothing waits for is not: it may be of the session before,
    /// and the store is now that of another grid.
    pub(super) fn gesture_downloaded(&mut self, item: Uuid, asset: Uuid, raw: Vec<u8>, result: Result<Gesture, String>) {
        if result.is_ok() {
            if self.gesture_state.waits_for(item, asset) {
                self.gesture_state.disk.write(self.scene.textures.cache_dir(), asset, raw);
            }
        } else if self.gesture_state.failed_early(item, asset) {
            return;
        }
        self.gesture_loaded(item, asset, result);
    }

    /// Every frame: the gestures read from the disk cache, then the next
    /// reads and requests. A gesture opened or played starts here at once,
    /// not at the next half-second poll (#3683).
    fn load_gestures(&mut self) {
        for (item, asset, gesture) in self.gesture_state.disk.finished() {
            match gesture {
                Some(gesture) => self.gesture_loaded(item, asset, Ok(gesture)),
                None => self.gesture_state.disk_missed(item, asset),
            }
        }
        if self.gesture_state.pending.is_empty() || !self.gesture_state.items_asked {
            return;
        }
        for (item, asset, _) in self.gesture_state.advance(Stage::Queued, Stage::Reading) {
            self.gesture_state.disk.read(self.scene.textures.cache_dir(), item, asset);
        }
        if self.demo || self.world.viewer_asset_url().is_some() {
            for (item, asset, urgent) in self.gesture_state.next_requests() {
                self.send(NetCommand::LoadGesture { item, asset, urgent });
            }
        }
    }

    fn gesture_active(&mut self, id: Uuid, on: bool, inform: bool) {
        self.gesture_state.manager.changed();
        if on {
            let changed = self.gesture_state.manager.active.insert(id);
            if changed
                && inform
                && let Some(entry) = self.gesture_state.manager.entries.get(&id)
                && !entry.asset.is_nil()
            {
                self.send(NetCommand::SetGestureActive {
                    item: id,
                    asset: entry.asset,
                    active: true,
                });
            }
        } else {
            let changed = self.gesture_state.cancel_load(id);
            let effects = self.gesture_state.manager.stop(id);
            self.gesture_effects(effects);
            if changed && inform {
                self.send(NetCommand::SetGestureActive {
                    item: id,
                    asset: Uuid::nil(),
                    active: false,
                });
                if let Some(cof) = crate::world::appearance::cof(&self.world.inventory) {
                    let removed: Vec<_> = self
                        .world
                        .inventory
                        .items
                        .values()
                        .filter(|it| it.parent == cof && it.asset_type == 24 && it.asset_id == id)
                        .map(|it| it.id)
                        .collect();
                    if !removed.is_empty() {
                        let change = Mutation {
                            operations: removed.iter().map(|id| Operation::Delete { id: *id, folder: false }).collect(),
                            refresh: vec![cof],
                            removed,
                            ..Default::default()
                        };
                        self.apply_inventory_action(crate::ui::inventory::InvAction::Edit(change));
                    }
                }
            }
        }
        self.world.active_gestures.clone_from(&self.gesture_state.manager.active);
    }

    pub(super) fn gesture_play(&mut self, id: Uuid, key: Option<u8>) {
        if !gesture_allowed(&self.world.rlva) {
            return;
        }
        if let Some(definition) = self.gesture_state.manager.entries.get(&id).map(|e| e.definition.clone()) {
            self.gesture_preview(id, definition, key);
        } else {
            self.gesture_request(id, false, true, None, false);
        }
    }

    /// Our voice level plays the `/voicelevel1..3` gestures when its step
    /// changes (#3476), as LLVOAvatar::idleUpdateVoiceVisualizer calls
    /// LLGestureMgr::triggerAndReviseString (indra/newview/llvoavatar.cpp,
    /// `crate::gestures::voice_level`). `own` is our participant's level and
    /// speaking state, `None` while our voice does not count (no nearby
    /// voice, or a call without ShowVoiceVisualizersInCalls): the step is
    /// then kept as it is, as the Second Life viewer skips the whole update.
    pub(super) fn voice_gesticulate(&mut self, own: Option<(f32, bool)>) {
        let Some((level, speaking)) = own else {
            return;
        };
        if let Some(trigger) = self.gesture_state.voice.update(Instant::now(), speaking, level)
            && let (_, Some(id)) = self.gesture_state.manager.revise(trigger)
        {
            self.gesture_play(id, None);
        }
    }

    fn gesture_preview(&mut self, id: Uuid, definition: Gesture, key: Option<u8>) {
        // LLGestureMgr::playGesture (indra/newview/llgesturemgr.cpp) stops
        // every play under @sendgesture, the gesture editor's Preview
        // (LLPreviewGesture::onClickPreview) included
        if !gesture_allowed(&self.world.rlva) {
            return;
        }
        for step in &definition.steps {
            match step {
                Step::Animation { asset, flags, .. } if flags & ANIM_STOP == 0 && !asset.is_nil() => {
                    self.scene.anims.preload_gesture(asset, &self.net.fetcher);
                }
                Step::Sound { asset, .. } if !asset.is_nil() => self.scene.sounds.preload_gesture(*asset, &self.net.fetcher),
                _ => {}
            }
        }
        self.gesture_state.manager.play(id, definition, key);
        self.tick_gestures();
    }

    fn tick_gestures(&mut self) {
        if !self.gesture_state.manager.has_playing() {
            return;
        }
        let signaled = self.world.animations_of(&self.world.agent_id).iter().map(|a| a.id).collect();
        let effects = self.gesture_state.manager.tick_ready(Instant::now(), &signaled, |step| match step {
            Step::Animation { asset, flags, .. } => asset.is_nil() || flags & ANIM_STOP != 0 || self.scene.anims.asset_settled(asset),
            Step::Sound { asset, .. } => asset.is_nil() || self.scene.sounds.asset_settled(asset),
            _ => true,
        });
        self.gesture_effects(effects);
    }

    /// send_sound_trigger (llviewermessage.cpp): a sound at our position,
    /// gain 1, heard by everyone around once the region relays it. Offline
    /// the demo plays it there itself, as the region's echo would.
    pub(super) fn send_sound_trigger(&mut self, asset: Uuid) {
        if asset.is_nil() {
            return;
        }
        if self.demo {
            log::info!("demo sound trigger: {asset}");
            self.scene
                .sounds
                .trigger(asset, self.world.agent.position, Some(self.world.agent_id), 1.0);
            return;
        }
        let Some(offset) = self.world.main_region.and_then(|handle| self.world.region_offset(handle)) else {
            return;
        };
        self.send(NetCommand::GestureSound {
            asset,
            position: self.world.agent.position - offset,
        });
    }

    fn gesture_effects(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::Animation(anim, start) => {
                    if self.demo {
                        let motions = self.world.animations.entry(self.world.agent_id).or_default();
                        motions.retain(|a| a.id != anim);
                        if start {
                            motions.push(crate::world::PlayingAnimation::from_signal(anim, 0, Instant::now(), None));
                        }
                    } else {
                        self.send(NetCommand::AgentAnimation { anim, start });
                    }
                }
                Effect::Sound(asset) => self.send_sound_trigger(asset),
                Effect::Chat(text) => {
                    let (channel, message) = crate::ui::chat::parse_channel(&text);
                    // LLGestureMgr::runStep: a step that is not a chat bar
                    // command is said as it is, an empty one included; a bare
                    // "/-1234" says an empty line to the scripts on that
                    // channel (#2095, send_chat_from_viewer: "Don't break
                    // null messages", fsnearbychathub.cpp).
                    if channel != 0 || !self.chat_command(&message) {
                        self.send(NetCommand::Chat {
                            message: crate::ui::emoji::expand_shortcodes(&message),
                            channel,
                            chat_type: ChatType::Normal,
                        });
                    }
                }
            }
        }
    }

    pub(super) fn gesture_action(&mut self, action: Action) {
        match action {
            Action::Open(id) => self.gesture_request(id, true, false, None, false),
            Action::Play(id) => {
                if self.gesture_state.manager.is_playing(id) {
                    let effects = self.gesture_state.manager.stop(id);
                    self.gesture_effects(effects);
                } else {
                    self.gesture_request(id, false, true, Some(true), true);
                }
            }
            Action::Preview(id, definition) => self.gesture_preview(id, definition, None),
            Action::Stop(id) => {
                let effects = self.gesture_state.manager.stop(id);
                self.gesture_effects(effects);
            }
            Action::Active(ids, on) => {
                for id in ids {
                    let Some(id) = rules::original(&self.world.inventory, id) else {
                        continue;
                    };
                    if rules::library(&self.world.inventory, id) || (on && rules::in_type(&self.world.inventory, id, 14)) {
                        continue;
                    }
                    if on {
                        self.gesture_request(id, false, false, Some(true), true);
                        if let Some(load) = self.gesture_state.pending.get_mut(&id) {
                            load.user = true;
                        }
                    } else {
                        self.gesture_active(id, false, true);
                    }
                }
            }
            Action::Save {
                item,
                definition,
                description,
                close,
            } => self.gesture_save(item, definition, description, close),
            Action::Create => {
                self.gesture_state.new_editor = true;
                let parent = rules::system(&self.world.inventory, 21).unwrap_or(self.world.inventory.root);
                self.apply_inventory_action(crate::ui::inventory::InvAction::Create {
                    parent,
                    kind: aurora_net::inventory::operations::NewItem::Gesture,
                    name: aurora_i18n::tr!("gesture-new-name").into(),
                });
                crate::ui::widgets::open_floater(&self.egui_ctx, "inventory", &mut self.panels.inventory);
            }
            Action::Delete(ids) => {
                // LLFloaterGesture::onDeleteSelected moves the gestures to the
                // Trash without a question (indra/newview/llfloatergesture.cpp).
                // Aurora asks as for any inventory Delete, until "Do not
                // show again" is ticked (#3507).
                let worn = crate::ui::appearance::items::worn_labels(&self.world).into_keys().collect();
                let mut actions = Vec::new();
                if crate::ui::inventory::delete_from_window(
                    &self.world.inventory,
                    &mut self.inventory_ui,
                    &self.settings.inventory,
                    worn,
                    &mut actions,
                    ids,
                ) {
                    crate::ui::widgets::open_floater(&self.egui_ctx, "inventory", &mut self.panels.inventory);
                }
                for action in actions {
                    self.apply_inventory_action(action);
                }
            }
            Action::ShowInventory(id) => {
                self.inventory_ui.show_original(&self.world.inventory, id);
                crate::ui::widgets::open_floater(&self.egui_ctx, "inventory", &mut self.panels.inventory);
            }
            Action::AddToOutfit(ids) => {
                if let Some(cof) = crate::world::appearance::cof(&self.world.inventory) {
                    let existing = crate::world::appearance::folder_links(&self.world.inventory, cof);
                    let links: Vec<_> = ids
                        .into_iter()
                        .filter(|id| !existing.iter().any(|l| l.target == *id))
                        .filter_map(|id| self.world.inventory.items.get(&id))
                        .filter(|it| it.asset_type == 21)
                        .map(|it| aurora_net::outfits::OutfitLink {
                            target: it.id,
                            name: it.name.clone(),
                            desc: it.desc.clone(),
                            folder: false,
                            inv_type: 20,
                        })
                        .collect();
                    if !links.is_empty() {
                        self.apply_inventory_action(crate::ui::inventory::InvAction::Edit(Mutation {
                            operations: vec![Operation::Links { parent: cof, links }],
                            refresh: vec![cof],
                            ..Default::default()
                        }));
                    }
                }
            }
            Action::Refresh => {
                self.gesture_state.scan_generation = None;
                self.gesture_state.manager.changed();
                self.gesture_state.ui.failed.clear();
                self.gesture_state.ui.message.clear();
                self.gesture_state
                    .manager
                    .entries
                    .retain(|id, _| self.gesture_state.manager.active.contains(id));
            }
        }
    }

    pub(super) fn update_gestures(&mut self) {
        self.seed_gesture_demo();
        if self.demo && std::env::var("AURORA_DEMO_GESTURES").is_ok_and(|v| v == "delete") {
            static STEP: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            const FRAMES: [u64; 4] = [600, 650, 700, 900];
            let step = STEP.load(std::sync::atomic::Ordering::Relaxed);
            if step < FRAMES.len() && self.frame_count >= FRAMES[step] {
                STEP.store(step + 1, std::sync::atomic::Ordering::Relaxed);
                let item = Uuid::from_u128(8106);
                if step == 1 {
                    let facts = crate::ui::inventory::Facts::from_world(&self.world, self.appearance_ui.pending.is_some());
                    let asked = self
                        .inventory_ui
                        .ask_detach_delete(&self.world.inventory, &self.settings.inventory, &facts, item);
                    log::info!("demo gesture delete: Detach and Delete asked: {asked:?}");
                }
                self.demo_detach_delete_steps("gesture delete", item, step == 2, step != 1);
            }
        }
        if self.demo
            && !self.gesture_state.demo_played
            && self.frame_count >= 650
            && std::env::var("AURORA_DEMO_GESTURES").is_ok_and(|v| v == "play")
        {
            self.gesture_state.demo_played = true;
            self.gesture_action(Action::Play(Uuid::from_u128(8106)));
            self.gesture_action(Action::Play(Uuid::from_u128(951001)));
        }
        self.gesture_state.manager.enabled = self
            .settings
            .gestures
            .accounts
            .get(&self.world.agent_id)
            .is_none_or(|prefs| prefs.enabled);
        if self.world.viewer_asset_url().is_some() || self.demo {
            let missing: Vec<_> = self
                .gesture_state
                .pending
                .keys()
                .filter(|id| !self.world.inventory.items.contains_key(id))
                .copied()
                .collect();
            let first = !std::mem::replace(&mut self.gesture_state.items_asked, true);
            if !missing.is_empty() && (first || self.gesture_state.generation != Some(self.world.inventory.generation)) {
                self.send(NetCommand::FetchItems {
                    items: missing,
                    owner: self.world.agent_id,
                });
            }
        }
        if self.gesture_state.generation != Some(self.world.inventory.generation) {
            self.gesture_state.generation = Some(self.world.inventory.generation);
            if let Some(cof) = crate::world::appearance::cof(&self.world.inventory)
                && self
                    .world
                    .inventory
                    .folders
                    .get(&cof)
                    .is_some_and(|f| f.state == FetchState::Fetched)
            {
                let missing: Vec<_> = crate::world::appearance::folder_links(&self.world.inventory, cof)
                    .iter()
                    .filter(|link| link.inv_type == 20 && !self.world.inventory.items.contains_key(&link.target))
                    .map(|link| link.target)
                    .filter(|id| self.gesture_state.missing_items.insert(*id))
                    .collect();
                for items in missing.chunks(100) {
                    self.send(NetCommand::FetchItems {
                        items: items.to_vec(),
                        owner: self.world.agent_id,
                    });
                }
                let current: BTreeSet<_> = crate::world::appearance::folder_links(&self.world.inventory, cof)
                    .iter()
                    .filter_map(|l| self.world.inventory.items.get(&l.target))
                    .filter(|it| it.asset_type == 21)
                    .map(|it| it.id)
                    .collect();
                let added: Vec<_> = current.difference(&self.gesture_state.cof).copied().collect();
                let removed: Vec<_> = self.gesture_state.cof.difference(&current).copied().collect();
                self.gesture_state.cof = current;
                for id in added {
                    self.gesture_request(id, false, false, Some(true), true);
                }
                for id in removed {
                    self.gesture_active(id, false, true);
                }
            }
            let trashed = self.gesture_state.unavailable(&self.world.inventory);
            for id in trashed {
                self.gesture_active(id, false, true);
            }
        }
    }

    /// LLAppViewer::idle steps the playing gestures (LLGestureMgr::update)
    /// at every frame. Stepped with the half-second poll above, a short
    /// wait lasted up to half a second more and a quick gesture played
    /// again before its steps had run (#915).
    pub(super) fn step_gestures(&mut self) {
        if self.demo && std::env::var("AURORA_DEMO_GESTURES").is_ok_and(|v| v == "replay") {
            self.demo_replay_keys();
        }
        // `channel`: its trigger sent from the chat bar, as a resident types it
        if self.demo && self.frame_count == 650 && std::env::var("AURORA_DEMO_GESTURES").is_ok_and(|v| v == "channel") {
            self.send_local_chat(crate::ui::chat::OutgoingChat {
                message: "/hudping".into(),
                channel: 0,
                chat_type: ChatType::Normal,
            });
        }
        // `channel-replace`: the replacement itself says "/5capture" (#1916)
        if self.demo && self.frame_count == 650 && std::env::var("AURORA_DEMO_GESTURES").is_ok_and(|v| v == "channel-replace") {
            self.send_local_chat(crate::ui::chat::OutgoingChat {
                message: "/hudreplace".into(),
                channel: 0,
                chat_type: ChatType::Normal,
            });
        }
        if self.demo && matches!(self.frame_count, 650 | 1010) && std::env::var("AURORA_DEMO_GESTURES").is_ok_and(|v| v == "once") {
            log::info!("demo gesture one-shot: play at frame {}", self.frame_count);
            self.gesture_play(Uuid::from_u128(DEMO_ONCE), None);
        }
        self.load_gestures();
        self.tick_gestures();
    }

    pub(super) fn show_gestures(&mut self, ctx: &egui::Context, p: &crate::theme::Palette) {
        if !self.panels.gestures && self.gesture_state.ui.editors.is_empty() {
            return;
        }
        if self.panels.gestures {
            if self.gesture_state.scan_generation != Some(self.world.inventory.generation) {
                self.gesture_state.scan_generation = Some(self.world.inventory.generation);
                let folders: Vec<_> = self
                    .world
                    .inventory
                    .folders
                    .values()
                    .filter(|f| f.info.type_default == 21 || rules::in_type(&self.world.inventory, f.info.id, 21))
                    .filter(|f| f.state == FetchState::Unknown)
                    .map(|f| f.info.id)
                    .collect();
                for folder in folders {
                    self.world.inventory.request(folder);
                }
            }
            self.gesture_state.ui.refresh_catalog(&self.world.inventory);
            let capacity = BACKGROUND_LOADS.saturating_sub(self.gesture_state.pending.len());
            let to_load: Vec<_> = self
                .gesture_state
                .ui
                .catalog
                .iter()
                .copied()
                .filter(|id| {
                    self.world.inventory.items.get(id).is_some_and(|it| {
                        !self.gesture_state.manager.entries.contains_key(id)
                            && !self.gesture_state.pending.contains_key(id)
                            && !self.gesture_state.ui.failed.contains_key(&(*id, it.asset_id))
                    })
                })
                .take(capacity)
                .collect();
            for id in to_load {
                self.gesture_request(id, false, false, None, false);
            }
        }
        let before = self.settings.gestures.clone();
        for action in crate::ui::gestures::show(
            ctx,
            p,
            &self.world.inventory,
            &self.gesture_state.manager,
            &mut self.gesture_state.ui,
            self.settings.gestures.accounts.entry(self.world.agent_id).or_default(),
            &mut self.panels.gestures,
        ) {
            self.gesture_action(action);
        }
        if before != self.settings.gestures {
            self.settings.save();
            self.gesture_state.manager.enabled = self
                .settings
                .gestures
                .accounts
                .get(&self.world.agent_id)
                .is_none_or(|prefs| prefs.enabled);
            if !self
                .settings
                .gestures
                .accounts
                .get(&self.world.agent_id)
                .is_none_or(|prefs| prefs.enabled)
            {
                let effects = self.gesture_state.manager.stop_all();
                self.gesture_effects(effects);
            }
        }
    }

    fn gesture_save(&mut self, item: Uuid, definition: Gesture, description: String, close: bool) {
        let Some(it) = self.world.inventory.items.get(&item) else {
            return;
        };
        let Some(editor) = self.gesture_state.ui.editors.get_mut(&item) else {
            return;
        };
        if crate::text_validation::require_edit(crate::text_validation::Policy::PrintableNoPipe, &it.desc, &description).is_err() {
            editor.message = crate::text_validation::reason(crate::text_validation::Policy::PrintableNoPipe).into();
            return;
        }
        if editor.saving.is_some() || rules::library(&self.world.inventory, item) {
            return;
        }
        if rules::held(&self.world.inventory, it) & rules::MODIFY == 0
            && (editor.saved.as_ref().is_none_or(|g| g.steps != definition.steps) || it.desc != description)
        {
            editor.message = aurora_i18n::tr!("gesture-modify-denied").into();
            return;
        }
        let data = match definition.encode() {
            Ok(data) if data.len() <= 1000 => data,
            Ok(_) => {
                editor.message = aurora_i18n::tr!("gesture-too-large").into();
                return;
            }
            Err(_) => {
                editor.message = aurora_i18n::tr!("gesture-invalid").into();
                return;
            }
        };
        let request = Uuid::new_v4();
        editor.saving = Some(request);
        editor.close_after_save = close;
        editor.message.clear();
        let metadata = description != it.desc;
        let parent = it.parent;
        self.gesture_state.saves.insert(
            request,
            Save {
                item,
                definition,
                description: description.clone(),
                data: data.clone(),
                metadata,
            },
        );
        if metadata {
            let change = Mutation {
                operations: vec![Operation::Patch {
                    id: item,
                    folder: false,
                    body: aurora_llsd::llsd_map! { "desc" => description },
                }],
                refresh: vec![parent],
                ..Default::default()
            };
            self.send(NetCommand::EditInventory { request, change });
        } else {
            self.send(NetCommand::SaveInventoryContent {
                request,
                item,
                asset_type: 21,
                lua: false,
                data,
            });
        }
    }

    pub(super) fn gesture_save_pending(&self, request: Uuid, item: Uuid) -> bool {
        self.gesture_state
            .saves
            .get(&request)
            .is_some_and(|s| s.item == item && !s.metadata)
    }

    pub(super) fn gesture_metadata_result(
        &mut self,
        request: Uuid,
        result: &Result<aurora_net::inventory::operations::Reply, String>,
    ) -> bool {
        let Some(save) = self.gesture_state.saves.get_mut(&request).filter(|s| s.metadata) else {
            return false;
        };
        save.metadata = false;
        let (item, data) = (save.item, save.data.clone());
        match result {
            Ok(reply) => {
                self.world.inventory.remove(&reply.removed);
                self.world.inventory.apply(reply.contents.clone());
                self.send(NetCommand::SaveInventoryContent {
                    request,
                    item,
                    asset_type: 21,
                    lua: false,
                    data,
                });
            }
            Err(error) => self.gesture_saved(request, item, Err(error.clone())),
        }
        true
    }

    pub(super) fn gesture_saved(&mut self, request: Uuid, item: Uuid, result: Result<aurora_net::inventory::InvItem, String>) {
        let Some(save) = self.gesture_state.saves.remove(&request) else {
            return;
        };
        if save.item != item {
            return;
        }
        if let Some(editor) = self.gesture_state.ui.editors.get_mut(&item) {
            editor.saving = None;
        }
        match result {
            Ok(saved) => {
                self.gesture_state.manager.changed();
                let asset = saved.asset_id;
                if !self.demo {
                    self.gesture_state.disk.write(self.scene.textures.cache_dir(), asset, save.data);
                }
                self.world.inventory.add_items(vec![saved]);
                if let Some(editor) = self.gesture_state.ui.editors.get_mut(&item) {
                    editor.saved = Some(save.definition.clone());
                    editor.saved_description = save.description;
                    if editor.close_after_save && !editor.dirty() {
                        editor.open = false;
                    }
                }
                // LLPreviewGesture::onSaveComplete → replaceGesture: no other
                // gesture is deactivated, whatever its shortcut (#4167)
                let effects = self.gesture_state.manager.replace(
                    item,
                    Entry {
                        asset,
                        definition: save.definition,
                    },
                );
                self.gesture_effects(effects);
                if self.gesture_state.manager.active.contains(&item) {
                    self.send(NetCommand::SetGestureActive { item, asset, active: true });
                }
            }
            Err(error) => {
                if let Some(editor) = self.gesture_state.ui.editors.get_mut(&item) {
                    editor.message = error;
                    editor.close_after_save = false;
                }
            }
        }
    }

    pub(super) fn gesture_demo_command(&mut self, command: &NetCommand) -> bool {
        match command {
            NetCommand::LoadGesture { item, asset, .. } => {
                let definition = self
                    .demo_documents
                    .get(item)
                    .map_or_else(|| Ok(Gesture::default()), |data| Gesture::decode(data).map_err(|e| e.to_string()));
                self.gesture_loaded(*item, *asset, definition);
                true
            }
            NetCommand::AgentAnimation { anim, start: false } if *anim == DEMO_ONCE_ANIM => {
                // Offline simulator echo of requestStopMotion, retaining every
                // unrelated signal. The real grid supplies AvatarAnimation.
                if let Some(motions) = self.world.animations.get_mut(&self.world.agent_id) {
                    motions.retain(|motion| motion.id != *anim);
                }
                true
            }
            NetCommand::SetGestureActive { .. } | NetCommand::GestureSound { .. } => true,
            _ => false,
        }
    }

    pub(super) fn gesture_demo_input(&mut self, raw: &mut egui::RawInput) {
        let mode = std::env::var("AURORA_DEMO_GESTURES").unwrap_or_default();
        if mode == "chat-keys" {
            raw.focused = true;
            if self.frame_count == 540 {
                self.chat_ui.input = aurora_i18n::tr!("gesture-demo-replacement").into();
                self.chat_ui.focus_request = true;
            }
            return;
        }
        if matches!(mode.as_str(), "communicate" | "communicate-open") {
            raw.focused = true;
            let mouse = match self.frame_count {
                540 => Some((egui::pos2(14.0, 11.0), Some(true))),
                541 => Some((egui::pos2(14.0, 11.0), Some(false))),
                560 => Some((egui::pos2(100.0, 62.0), None)),
                650 if mode == "communicate-open" => Some((egui::pos2(245.0, 84.0), Some(true))),
                651 if mode == "communicate-open" => Some((egui::pos2(245.0, 84.0), Some(false))),
                _ => None,
            };
            if let Some((pos, pressed)) = mouse {
                raw.events.push(egui::Event::PointerMoved(pos));
                if let Some(pressed) = pressed {
                    raw.events.push(egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
            }
            return;
        }
        if !matches!(mode.as_str(), "completion" | "completion-send" | "list") {
            return;
        }
        // The synthetic keystrokes own egui focus even when the automated
        // demo window is behind the user's current desktop window.
        raw.focused = true;
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        match self.frame_count {
            540 => self.chat_ui.focus_request = true,
            // `list` (#980): `/h` lists `/hello` and `/hug`, the arrow
            // writes the first
            550 if mode == "list" => raw.events.push(egui::Event::Text("/h".into())),
            600 if mode == "list" => raw.events.push(key(egui::Key::ArrowDown)),
            550 => raw.events.push(egui::Event::Text("/ej".into())),
            650 if mode == "completion-send" => raw.events.push(egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }),
            _ => {}
        }
    }

    fn seed_gesture_demo(&mut self) {
        if !self.demo || self.gesture_state.demo_seeded || std::env::var_os("AURORA_DEMO_GESTURES").is_none() {
            return;
        }
        self.gesture_state.demo_seeded = true;
        crate::world::inventory::demo::seed(&mut self.world.inventory, self.world.agent_id);
        let definition = Gesture {
            trigger: if std::env::var("AURORA_DEMO_GESTURES").is_ok_and(|v| v.starts_with("completion")) {
                "/eject"
            } else {
                "/hello"
            }
            .into(),
            replacement: aurora_i18n::tr!("gesture-demo-replacement").into(),
            key: if std::env::var("AURORA_DEMO_GESTURES").is_ok_and(|v| v == "numpad") {
                b'6'
            } else {
                0xa8
            },
            steps: vec![
                Step::Chat {
                    text: aurora_i18n::tr!("gesture-demo-chat").into(),
                    flags: 0,
                },
                Step::Wait {
                    seconds: 1.0,
                    flags: aurora_assets::gesture::WAIT_TIME,
                },
                Step::Chat {
                    text: "/28574 T4".into(),
                    flags: 0,
                },
            ],
            ..Default::default()
        };
        let item = Uuid::from_u128(8106);
        if let Ok(data) = definition.encode() {
            self.demo_documents.insert(item, data);
        }
        self.gesture_request(item, false, false, Some(true), false);
        let replay = std::env::var("AURORA_DEMO_GESTURES").is_ok_and(|v| v == "replay");
        if std::env::var("AURORA_DEMO_GESTURES").is_ok_and(|v| v == "once") {
            let mut animation = crate::demo::loop_animation();
            animation.looping = false;
            let bound = crate::scene::anim::BoundAnim::bind(animation, &self.scene.avatar_lib.rig);
            self.scene.anims.insert(DEMO_ONCE_ANIM, std::sync::Arc::new(bound));
        }
        let (sound, clip) = crate::demo::chime();
        self.scene.sounds.insert(sound, clip);
        if let Some(mut sound_item) = self.world.inventory.items.get(&Uuid::from_u128(8105)).cloned() {
            sound_item.asset_id = sound;
            self.world.inventory.add_items(vec![sound_item]);
        }
        if let Some(template) = self.world.inventory.items.get(&item).cloned() {
            if std::env::var("AURORA_DEMO_GESTURES").is_ok_and(|v| v == "chat-keys") {
                for mask in [0, 1, 4, 5] {
                    let shortcut = crate::gestures::keys::shortcut(0xa6, mask);
                    let name = format!("{} ({shortcut})", template.name);
                    self.seed_demo_gesture(
                        &template,
                        951200 + u128::from(mask),
                        &name,
                        Gesture {
                            key: 0xa6,
                            mask,
                            steps: vec![Step::Chat {
                                text: format!("{shortcut}: {}", aurora_i18n::tr!("gesture-demo-chat")),
                                flags: 0,
                            }],
                            ..Default::default()
                        },
                        true,
                    );
                }
            }
            for (id, name, trigger, key, steps, active) in [
                (
                    951001,
                    aurora_i18n::tr!("gesture-demo-animation-name"),
                    "/wave",
                    0xa9,
                    vec![
                        Step::Animation {
                            name: aurora_i18n::tr!("gesture-demo-animation-name").into(),
                            asset: crate::demo::IDLE_ANIM,
                            flags: 0,
                        },
                        Step::Wait {
                            seconds: 1.0,
                            flags: aurora_assets::gesture::WAIT_TIME,
                        },
                        Step::Animation {
                            name: aurora_i18n::tr!("gesture-demo-animation-name").into(),
                            asset: crate::demo::IDLE_ANIM,
                            flags: ANIM_STOP,
                        },
                        Step::Wait {
                            seconds: 0.0,
                            flags: aurora_assets::gesture::WAIT_ANIMATIONS,
                        },
                        Step::Chat {
                            text: aurora_i18n::tr!("gesture-demo-finished").into(),
                            flags: 0,
                        },
                    ],
                    true,
                ),
                (
                    951002,
                    aurora_i18n::tr!("gesture-demo-sound-name"),
                    "/chime",
                    0xaa,
                    vec![Step::Sound {
                        name: aurora_i18n::tr!("gesture-demo-sound-name").into(),
                        asset: sound,
                        flags: 0,
                    }],
                    false,
                ),
            ] {
                let definition = Gesture {
                    trigger: trigger.into(),
                    key,
                    steps,
                    ..Default::default()
                };
                self.seed_demo_gesture(&template, id, name, definition, active);
            }
            if std::env::var("AURORA_DEMO_GESTURES").is_ok_and(|v| v == "once") {
                self.seed_demo_gesture(
                    &template,
                    DEMO_ONCE,
                    aurora_i18n::tr!("gesture-demo-animation-name"),
                    Gesture {
                        trigger: "/once".into(),
                        key: 0xa6,
                        steps: vec![
                            Step::Animation {
                                name: aurora_i18n::tr!("gesture-demo-animation-name").into(),
                                asset: DEMO_ONCE_ANIM,
                                flags: 0,
                            },
                            Step::Wait {
                                seconds: 0.0,
                                flags: aurora_assets::gesture::WAIT_ANIMATIONS,
                            },
                            Step::Chat {
                                text: aurora_i18n::tr!("gesture-demo-finished").into(),
                                flags: 0,
                            },
                        ],
                        ..Default::default()
                    },
                    true,
                );
            }
            if replay {
                for (id, name, definition) in demo_replay_gestures(sound) {
                    self.seed_demo_gesture(&template, id, name, definition, true);
                }
            }
            if std::env::var("AURORA_DEMO_GESTURES").is_ok_and(|v| v == "channel") {
                self.seed_demo_gesture(
                    &template,
                    951006,
                    aurora_i18n::tr!("gesture-demo-channel-name"),
                    demo_channel_gesture(),
                    true,
                );
            }
            if std::env::var("AURORA_DEMO_GESTURES").is_ok_and(|v| v == "channel-replace") {
                self.seed_demo_gesture(
                    &template,
                    951008,
                    aurora_i18n::tr!("gesture-demo-channel-replace-name"),
                    demo_channel_replace_gesture(),
                    true,
                );
            }
            if std::env::var("AURORA_DEMO_GESTURES").is_ok_and(|v| v == "list") {
                let hug = Gesture {
                    trigger: "/hug".into(),
                    steps: vec![Step::Chat {
                        text: aurora_i18n::tr!("gesture-demo-chat").into(),
                        flags: 0,
                    }],
                    ..Default::default()
                };
                self.seed_demo_gesture(&template, 951007, aurora_i18n::tr!("gesture-demo-hug-name"), hug, true);
            }
            // `AURORA_DEMO_GESTURES=voicelevel` (with `AURORA_DEMO_VOICE=speaking`):
            // a head's three voice gestures, each saying its step (#3476)
            if std::env::var("AURORA_DEMO_GESTURES").is_ok_and(|v| v == "voicelevel") {
                for (n, trigger) in (1_i64..).zip(crate::gestures::voice_level::TRIGGERS) {
                    let name = aurora_i18n::tr!("gesture-demo-voice-level", level = n);
                    let definition = Gesture {
                        trigger: trigger.into(),
                        steps: vec![Step::Chat {
                            text: name.clone(),
                            flags: 0,
                        }],
                        ..Default::default()
                    };
                    self.seed_demo_gesture(&template, 951300 + n as u128, &name, definition, true);
                }
            }
        }
        // the list of the chat bar is shown alone
        self.panels.gestures =
            !std::env::var("AURORA_DEMO_GESTURES").is_ok_and(|v| v.starts_with("communicate") || v == "list" || v == "chat-keys");
        if std::env::var("AURORA_DEMO_GESTURES").is_ok_and(|v| matches!(v.as_str(), "editor" | "numpad")) {
            self.gesture_action(Action::Open(item));
        }
        if replay {
            self.gesture_action(Action::Open(Uuid::from_u128(DEMO_CTRL_B)));
        }
    }

    fn seed_demo_gesture(&mut self, template: &aurora_net::inventory::InvItem, id: u128, name: &str, definition: Gesture, active: bool) {
        let mut it = template.clone();
        it.id = Uuid::from_u128(id);
        it.asset_id = Uuid::from_u128(id + 100);
        it.name = name.into();
        if let Ok(data) = definition.encode() {
            self.demo_documents.insert(it.id, data);
        }
        let item = it.id;
        self.world.inventory.add_items(vec![it]);
        self.gesture_request(item, false, false, active.then_some(true), false);
    }

    /// `AURORA_DEMO_GESTURES=replay`: the clap gesture's key pressed three
    /// times a quarter of a second apart, then Ctrl+Z and Ctrl+B, through the
    /// same rules as a real key press (the build shortcuts first).
    fn demo_replay_keys(&mut self) {
        let press = match self.frame_count {
            650 | 665 | 680 => Some((DEMO_CLAP_KEY, 0)),
            760 => Some((b'Z', 1)),
            780 => Some((b'B', 1)),
            _ => None,
        };
        let Some((key, mask)) = press else {
            return;
        };
        let taken = crate::build::ui::Shortcut::for_gesture_key(key, mask, self.build.open);
        let played = if taken.is_none() {
            self.gesture_state.manager.key_trigger(key, mask)
        } else {
            None
        };
        log::info!(
            "demo gesture key {}: {}",
            crate::gestures::keys::shortcut(key, mask),
            match (taken, played) {
                (Some(shortcut), _) => format!("kept by the build shortcut {shortcut:?}"),
                (None, Some(id)) => format!("plays {id}"),
                (None, None) => "no gesture".to_owned(),
            }
        );
        if let Some(id) = played {
            self.gesture_play(id, Some(key));
        }
        self.gesture_state.manager.release(Some(key));
    }
}

/// The `channel` scenario's gesture: commands to worn scripts, on a
/// negative channel, then a positive one with and without the space (#952).
fn demo_channel_gesture() -> Gesture {
    let chat = |text: &str| Step::Chat {
        text: text.into(),
        flags: 0,
    };
    Gesture {
        trigger: "/hudping".into(),
        steps: vec![chat("/-4242 ping"), chat("/5 test"), chat("/5test"), chat("/-4242")],
        ..Default::default()
    }
}

/// The `channel-replace` scenario's gesture: a replacement opening with a
/// channel, as a gesture made in the Legacy Viewer may have (#1916).
fn demo_channel_replace_gesture() -> Gesture {
    Gesture {
        trigger: "/hudreplace".into(),
        replacement: "/5capture".into(),
        ..Default::default()
    }
}

const DEMO_ONCE: u128 = 951009;
const DEMO_ONCE_ANIM: Uuid = Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0000_0000_2931);
const DEMO_CLAP_KEY: u8 = 0xa7;
const DEMO_CTRL_B: u128 = 951005;

/// The `replay` scenario's gestures: a clap (a sound three times with short
/// waits, the kind of gesture played back to back) and two Ctrl shortcuts.
fn demo_replay_gestures(sound: Uuid) -> Vec<(u128, &'static str, Gesture)> {
    let clap = |name| Step::Sound {
        name,
        asset: sound,
        flags: 0,
    };
    let wait = || Step::Wait {
        seconds: 0.3,
        flags: aurora_assets::gesture::WAIT_TIME,
    };
    let name = aurora_i18n::tr!("gesture-demo-sound-name");
    let chat = |text: &str| Step::Chat {
        text: text.into(),
        flags: 0,
    };
    vec![
        (
            951003,
            aurora_i18n::tr!("gesture-demo-clap-name"),
            Gesture {
                trigger: "/clap".into(),
                key: DEMO_CLAP_KEY,
                steps: vec![clap(name.into()), wait(), clap(name.into()), wait(), clap(name.into())],
                ..Default::default()
            },
        ),
        (
            951004,
            "Ctrl+Z",
            Gesture {
                key: b'Z',
                mask: 1,
                steps: vec![chat("Ctrl+Z")],
                ..Default::default()
            },
        ),
        (
            DEMO_CTRL_B,
            "Ctrl+B",
            Gesture {
                key: b'B',
                mask: 1,
                steps: vec![chat("Ctrl+B")],
                ..Default::default()
            },
        ),
    ]
}

/// RlvActions::canPlayGestures (indra/newview/rlvactions.cpp).
fn gesture_allowed(rlva: &crate::world::rlva::Rlva) -> bool {
    !rlva.has("sendgesture")
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A gesture's commands to worn scripts (#952): its chat steps run in
    /// one step, in their order, each on its own channel, the minus sign of
    /// a negative channel kept (sent as a dialog answer by aurora-net).
    #[test]
    fn channel_chat_steps_run_in_order_on_their_channels() {
        let mut manager = Manager::default();
        let id = Uuid::from_u128(1);
        manager.play(id, demo_channel_gesture(), None);
        let sent: Vec<_> = manager
            .tick(Instant::now(), &BTreeSet::new())
            .into_iter()
            .map(|effect| match effect {
                Effect::Chat(text) => crate::ui::chat::parse_channel(&text),
                other => panic!("unexpected {other:?}"),
            })
            .collect();
        assert_eq!(
            sent,
            [
                (-4242, "ping".into()),
                (5, "test".into()),
                (5, "test".into()),
                (-4242, String::new())
            ]
        );
        assert!(!manager.is_playing(id));
    }

    /// The demo simulator echoes channel 0 as our local chat, and lets only
    /// its worn listener answer a script channel, as the grid does.
    #[test]
    fn demo_channel_chat_is_heard_by_scripts_not_echoed() {
        let reply = |channel| {
            crate::demo::demo_reply(&NetCommand::Chat {
                message: "ping".into(),
                channel,
                chat_type: ChatType::Normal,
            })
        };
        for channel in [-4242, 5] {
            let events = reply(channel);
            assert!(
                matches!(&events[..], [aurora_net::NetEvent::Chat(c)] if c.source_type == aurora_net::ChatSourceType::Object && c.message.contains("ping")),
                "channel {channel}: {events:?}"
            );
        }
        assert!(matches!(
            &reply(0)[..],
            [aurora_net::NetEvent::Chat(c)] if c.source_type == aurora_net::ChatSourceType::Agent && c.message == "ping"
        ));
    }

    #[test]
    fn restore_waits_for_inventory_but_removed_known_items_are_deactivated() {
        let mut state = State::default();
        let item = Uuid::from_u128(8106);
        let mut inv = crate::world::inventory::Inventory::default();
        state.manager.active.insert(item);
        assert!(state.unavailable(&inv).is_empty(), "login metadata has not arrived");
        crate::world::inventory::demo::seed(&mut inv, Uuid::from_u128(2));
        assert!(state.unavailable(&inv).is_empty());
        inv.items.remove(&item);
        assert_eq!(state.unavailable(&inv), [item]);
    }
    /// #2500: opening the window loads every listed gesture; one that cannot
    /// be read is marked on its row only, and the window's message names a
    /// gesture only for a load the resident started.
    #[test]
    fn a_background_load_failure_leaves_the_window_message_empty() {
        let mut state = State::default();
        let (item, asset) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let error = aurora_i18n::tr!("gesture-invalid").to_owned();
        let fail = |state: &mut State, open, play, active, inform| {
            state.queue_load(item, asset, open, play, active, inform);
            let load = state.take_load(item, asset).expect("pending load");
            state.load_failed(item, asset, "Wave", load.user, error.clone());
        };
        // the window's scan, then an outfit change activating it
        fail(&mut state, false, false, None, false);
        fail(&mut state, false, false, Some(true), true);
        assert_eq!(state.ui.message, "");
        assert_eq!(state.ui.failed.get(&(item, asset)), Some(&error));
        assert!(!state.manager.active.contains(&item));
        fail(&mut state, false, true, Some(true), true);
        let message = &state.ui.message;
        assert!(message.contains("Wave") && message.contains(&error), "{message}");
    }
    #[test]
    fn activation_can_be_cancelled_before_loading_and_stale_results_do_not_replace_new_requests() {
        let mut state = State::default();
        let item = Uuid::from_u128(1);
        let old = Uuid::from_u128(2);
        let new = Uuid::from_u128(3);
        state.queue_load(item, old, false, true, Some(true), true);
        assert!(state.manager.active.contains(&item));
        state.cancel_load(item);
        assert!(!state.manager.active.contains(&item));
        let load = state.take_load(item, old).expect("pending load");
        assert_eq!(load.active, Some(false));
        assert!(!load.play);
        state.queue_load(item, old, true, false, None, false);
        state.queue_load(item, new, true, false, None, false);
        assert!(!state.waits_for(item, old) && state.waits_for(item, new));
        assert!(!State::default().waits_for(item, new), "nor does the next session");
        assert!(state.take_load(item, old).is_none());
        assert_eq!(state.take_load(item, new).expect("new load").asset, new);
    }

    /// #3683: the gesture the resident opens or plays goes out first, however
    /// long the list the Gestures window reads.
    #[test]
    fn an_opened_gesture_is_requested_before_the_list() {
        let mut state = State::default();
        let asset = |n: u128| Uuid::from_u128(1000 + n);
        for n in 1..=40 {
            state.queue_load(Uuid::from_u128(n), asset(n), false, false, None, false);
        }
        let restored = Uuid::from_u128(50);
        state.queue_load(restored, asset(50), false, false, Some(true), false);
        let reads = state.advance(Stage::Queued, Stage::Reading);
        assert_eq!(reads.len(), BACKGROUND_LOADS);
        assert_eq!(reads[0], (restored, asset(50), false), "the active gestures before the list");
        let opened = Uuid::from_u128(99);
        state.queue_load(opened, asset(99), true, false, None, false);
        assert_eq!(
            state.advance(Stage::Queued, Stage::Reading),
            [(opened, asset(99), true)],
            "though the list takes every place"
        );
        assert!(
            state.next_requests().is_empty(),
            "nothing is downloaded before the disk has answered"
        );
        for (item, asset, _) in reads.iter().copied().chain([(opened, asset(99), true)]) {
            state.disk_missed(item, asset);
        }
        let requests = state.next_requests();
        assert_eq!(requests[0], (opened, asset(99), true));
        assert_eq!(requests.len(), 1 + BACKGROUND_LOADS);
        assert!(requests[1..].iter().all(|(_, _, urgent)| !urgent));
        assert!(state.next_requests().is_empty(), "each is asked once");

        // one of the list, already requested, then played
        let listed = requests[5].0;
        state.queue_load(listed, requests[5].1, false, true, None, false);
        assert_eq!(state.next_requests(), [(listed, requests[5].1, true)]);
        assert!(state.next_requests().is_empty(), "ahead only once");
        assert!(
            state.failed_early(listed, requests[5].1),
            "the list's failure leaves the load to the second request"
        );
        assert!(!state.failed_early(listed, requests[5].1), "the last failure is the load's");
        assert!(!state.failed_early(opened, asset(99)), "a load asked once fails at once");
    }

    /// A read of the asset an item had before does not move its new load on.
    #[test]
    fn a_stale_read_leaves_the_new_load_alone() {
        let mut state = State::default();
        let (item, old, new) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        state.queue_load(item, old, true, false, None, false);
        state.advance(Stage::Queued, Stage::Reading);
        state.queue_load(item, new, true, false, None, false);
        state.disk_missed(item, old);
        assert!(state.next_requests().is_empty());
        assert_eq!(state.advance(Stage::Queued, Stage::Reading), [(item, new, true)]);
        state.disk_missed(item, new);
        assert_eq!(state.next_requests(), [(item, new, true)]);
    }

    /// LLGestureMgr::playGesture: @sendgesture stops the editor's Preview
    /// too, which plays the gesture through `gesture_preview`.
    #[test]
    fn rlva_sendgesture_stops_every_gesture_play() {
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = Uuid::from_u128(1);
        world.rlva.configure(true);
        assert!(gesture_allowed(&world.rlva));
        world.rlva_console_input("@sendgesture=n");
        assert!(!gesture_allowed(&world.rlva));
    }
}
