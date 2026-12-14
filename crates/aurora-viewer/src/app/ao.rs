// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fslslbridge.cpp, newview/fslslbridge.h
//     Copyright (C) 2011-2017, The Phoenix Firestorm Project, Inc.
//     originally LGPL 2.1 only
//   newview/llviewercontrol.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/app_settings/settings_per_account.xml,
//   newview/skins/default/xui/en/panel_preferences_firestorm.xml,
//   newview/skins/default/xui/en/notifications.xml,
//   newview/skins/default/xui/en/strings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! AO orchestration: inventory work stays on the existing network runtime.

use super::*;
use crate::ao::{inventory, runtime};
use crate::ui::ao::{Action, Pending};
use crate::world::inventory::FetchState;
use uuid::Uuid;

impl App {
    pub(super) fn poll_ao(&mut self) {
        if !self.in_world() || self.world.agent_id.is_nil() {
            return;
        }
        if self.ao_agent != self.world.agent_id {
            self.ao_agent = self.world.agent_id;
            self.ao_catalog = Default::default();
            self.ao_bootstrap = Default::default();
            let choices = self
                .settings
                .ao
                .accounts
                .get(&self.ao_agent)
                .map(|a| a.animations.clone())
                .unwrap_or_default();
            self.ao_runtime = runtime::Runtime::with_choices(choices);
            self.ao_held_changes.clear();
            // (the preview's stage model goes with the old window's state)
            self.ao_ui.stage.stage.clear(&self.scene);
            self.ao_preview_body = None;
            self.ao_preview_light = None;
            self.ao_ui = Default::default();
            self.ao_missing.clear();
            self.ao_default_applied = false;
            self.world.ao_pose = None;
        }
        if self.demo && self.ao_demo.is_some() {
            let ready = !matches!(self.ao_demo.as_deref(), Some("firestorm-wait" | "folder-names-wait")) || self.frame_count >= 720;
            crate::ao::demo::inventory_services(&mut self.world, ready);
        }
        if self.demo && self.frame_count == 360 {
            match self.ao_demo.as_deref() {
                // the Mini AO window alone, without the manager
                Some("mini") => self.panels.ao = false,
                Some(mode) if mode.starts_with("quick") => {
                    self.panels.ao = false;
                    self.toolbar_ui.ao_quick.open = true;
                }
                Some("unavailable") => {
                    // The catalogue has already loaded #Aurora. OpenSim's
                    // Hypergrid rename keeps the id and the parent.
                    let brand = inventory::child(&self.world.inventory, self.world.inventory.root, "#Aurora");
                    if let Some(mut info) = brand.and_then(|id| self.world.inventory.folders.get(&id)).map(|f| f.info.clone()) {
                        info.name = "#Aurora (Unavailable)".into();
                        info.version = -1;
                        self.world.inventory.server_updated(vec![info], Vec::new());
                    }
                    self.panels.inventory = true;
                    self.inventory_ui
                        .open_folders([Some(self.world.inventory.root), brand].into_iter().flatten());
                    crate::ui::widgets::place_floater(&self.egui_ctx, "ao", egui::pos2(90.0, 80.0), egui::vec2(600.0, 710.0));
                }
                Some("folder-names" | "folder-names-wait") => {
                    self.panels.inventory = true;
                    let inv = &self.world.inventory;
                    let brand = inventory::child(inv, inv.root, "#Aurora");
                    let bridge = brand.and_then(|brand| {
                        inventory::child(inv, brand, crate::world::bridge::SUBFOLDER).or_else(|| inventory::child(inv, brand, "Bridge"))
                    });
                    self.inventory_ui
                        .open_folders([Some(inv.root), brand, bridge].into_iter().flatten());
                    crate::ui::widgets::place_floater(&self.egui_ctx, "ao", egui::pos2(90.0, 80.0), egui::vec2(760.0, 710.0));
                }
                Some(mode @ ("migrate" | "migrate-done" | "migrate-swim" | "migrate-alchemy" | "migrate-alchemy-done")) => {
                    self.panels.ao = true;
                    let mut migration = crate::ao::migration::Migration::default();
                    migration.set_alchemy(mode.starts_with("migrate-alchemy"));
                    self.ao_ui.migration = Some(migration);
                }
                Some("movement" | "swim-missing") => self.open_movement(),
                Some("movement-rebound") => {
                    use crate::keybinds::{Action as KeyAction, Binding, Input, Mods};
                    use winit::keyboard::KeyCode;
                    self.settings
                        .keybinds
                        .set(KeyAction::Up, 0, Some(Binding::captured(Input::key(KeyCode::F10), Mods::default())));
                    self.settings.keybinds.set(
                        KeyAction::Up,
                        1,
                        Some(Binding::captured(
                            Input::Mouse("Back".into()),
                            Mods {
                                alt: true,
                                ..Default::default()
                            },
                        )),
                    );
                    self.settings.keybinds.set(
                        KeyAction::Down,
                        0,
                        Some(Binding::captured(Input::key(KeyCode::F11), Mods::default())),
                    );
                    self.settings.keybinds.set(KeyAction::Down, 1, None);
                    self.open_movement();
                    crate::ui::widgets::size_floater(&self.egui_ctx, "ao", egui::vec2(1240.0, 760.0));
                }
                Some(mode) if mode.starts_with("interface") => {
                    self.panels.ao = true;
                    self.ao_ui.interface_demo(mode, &self.ao_catalog);
                    if mode == "interface-group"
                        && let Some(set) = self.ao_catalog.selected(
                            self.settings
                                .ao
                                .accounts
                                .get(&self.world.agent_id)
                                .map_or(Uuid::nil(), |a| a.selected),
                        )
                        && let Some(c) = set.states.get(&crate::ao::State::Standing)
                        && let Some(index) = c.steps.iter().position(|s| s.group)
                    {
                        self.ao_runtime.choose(crate::ao::State::Standing, c.folder, index);
                    }
                    crate::ui::widgets::place_floater(&self.egui_ctx, "ao", egui::pos2(160.0, 90.0), egui::vec2(1240.0, 760.0));
                }
                Some("swim") => {
                    self.panels.ao = true;
                    self.ao_ui.state = crate::ao::State::SwimmingForward;
                    // Expand only the owned offline capture; ordinary users
                    // retain the manager's saved size and can scroll/resize it.
                    crate::ui::widgets::place_floater(&self.egui_ctx, "ao", egui::pos2(160.0, 90.0), egui::vec2(1240.0, 760.0));
                }
                _ => {}
            }
        }
        self.ao_catalog.refresh(&mut self.world.inventory);
        if self.demo
            && crate::ao::water_demo::mode().is_some()
            && let Some(selected) = crate::ao::water_demo::install(&mut self.scene, &mut self.ao_catalog)
        {
            self.settings.ao.accounts.insert(
                self.world.agent_id,
                crate::ao::Account {
                    enabled: true,
                    selected,
                    ..Default::default()
                },
            );
            if self.frame_count <= 720 {
                let walking = crate::ao::water_demo::mode().is_some_and(|m| m.starts_with("water-"));
                self.settings
                    .movements
                    .entry(self.world.agent_id)
                    .or_default()
                    .set_water_mode(walking, true, true);
            }
            // Inventory polling need not visit the exact rendered frame 720.
            if matches!(crate::ao::water_demo::mode(), Some("water-walk-ui" | "swim-ui")) && (720..780).contains(&self.frame_count) {
                self.open_movement();
                crate::ui::widgets::open_floater(&self.egui_ctx, "ao", &mut self.panels.ao);
                crate::ui::widgets::place_floater(&self.egui_ctx, "ao", egui::pos2(60.0, 80.0), egui::vec2(1240.0, 760.0));
            }
            if self.frame_count == 720 {
                if let Some(index) = match crate::ao::water_demo::mode() {
                    Some("swim-crawl") => Some(1),
                    Some("swim-back") => Some(2),
                    _ => None,
                } {
                    self.ao_runtime
                        .choose(crate::ao::State::SwimmingForward, crate::ao::water_demo::asset(1), index);
                }
                self.settings.name_tag_distance = 0.0;
                self.panels.chat = false;
                self.panels.people = false;
                self.panels.inventory = false;
                self.panels.perf = false;
                self.movelock_ui.open = false;
                if crate::ao::water_demo::mode().is_some_and(|m| m.starts_with("slots")) {
                    self.ao_ui.tab = 0;
                    crate::ui::widgets::open_floater(&self.egui_ctx, "ao", &mut self.panels.ao);
                    crate::ui::widgets::place_floater(&self.egui_ctx, "ao", egui::pos2(100.0, 80.0), egui::vec2(1240.0, 760.0));
                    self.ao_ui.state = match crate::ao::water_demo::mode() {
                        Some("slots-surface") => crate::ao::State::SwimmingForward,
                        Some("slots-underwater") => crate::ao::State::UnderwaterSwimming,
                        _ => crate::ao::State::WaterCannonball,
                    };
                    log::debug!("offline water editor: {:?}", self.ao_ui.state);
                }
            }
        }

        let selected = self
            .settings
            .ao
            .accounts
            .get(&self.world.agent_id)
            .map_or(Uuid::nil(), |a| a.selected);
        let writable = crate::ao::bootstrap::Bootstrap::writable(&self.world);
        if !self.ao_ui.busy()
            && !(self.demo && crate::ao::water_demo::mode().is_some())
            && let Some(result) = self
                .ao_bootstrap
                .poll(&mut self.world.inventory, &self.ao_catalog, selected, writable)
        {
            match result {
                Ok((change, select)) => self.apply_ao_action(Action::Edit(change, select)),
                Err(reason) => self.ao_ui.message = reason,
            }
        }
        self.ao_ui.startup_loading = self.ao_bootstrap.loading();
        if let Some(migration) = self.ao_ui.migration.as_mut() {
            migration.refresh(&mut self.world.inventory, writable);
        }
        if self.demo
            && matches!(
                self.ao_demo.as_deref(),
                Some("migrate-done" | "migrate-swim" | "migrate-alchemy-done")
            )
            && self.frame_count == 720
        {
            if let Some(migration) = self.ao_ui.migration.as_mut()
                && let Some(id) = migration
                    .source
                    .sets
                    .iter()
                    .find(|s| ["Firestorm Walk Set", "Alchemy Dance Set"].contains(&s.name.as_str()))
                    .map(|s| s.id)
            {
                migration.select(id);
            }
            self.apply_ao_action(Action::Migrate);
        }
        if self.demo && self.ao_demo.as_deref() == Some("migrate-swim") && self.frame_count == 900 {
            self.ao_ui.state = crate::ao::State::UnderwaterFloating;
        }
        if self.demo && self.frame_count == 600 && matches!(self.ao_demo.as_deref(), Some("scripted" | "scripted-stands")) {
            // Close the manager, the map and the minimap so the card is not
            // behind them.
            self.panels.ao = false;
            self.panels.world_map = false;
            self.panels.minimap = false;
            self.apply_scripted_ao(if self.ao_demo.as_deref() == Some("scripted-stands") {
                crate::world::bridge::ScriptedAo::StandOff
            } else {
                crate::world::bridge::ScriptedAo::Off
            });
        }
        if self.demo && self.frame_count == 900 && matches!(self.ao_demo.as_deref(), Some("scripted" | "scripted-stands")) {
            self.apply_scripted_ao(if self.ao_demo.as_deref() == Some("scripted-stands") {
                crate::world::bridge::ScriptedAo::StandOn
            } else {
                crate::world::bridge::ScriptedAo::On
            });
        }
        if !self.ao_default_applied && self.ao_catalog.root.is_some() && !self.ao_catalog.loading {
            if !self.ao_catalog.sets.iter().any(|s| s.id == selected)
                && let Some(set) = self.ao_catalog.sets.iter().find(|s| s.default)
            {
                self.settings.ao.accounts.entry(self.world.agent_id).or_default().selected = set.id;
            }
            self.ao_default_applied = true;
        }
        let missing: Vec<_> = self
            .ao_catalog
            .missing
            .iter()
            .chain(self.ao_bootstrap.missing())
            .chain(self.ao_ui.migration.iter().flat_map(|m| &m.source.missing))
            .copied()
            .filter(|id| self.ao_missing.insert(*id))
            .collect();
        for chunk in missing.chunks(100) {
            self.send(NetCommand::FetchItems {
                items: chunk.to_vec(),
                owner: self.world.agent_id,
            });
        }
        if let Some(item) = self.ao_ui.import_folder {
            let Some(note) = self.world.inventory.items.get(&item).cloned() else {
                self.ao_ui.import_folder = None;
                return;
            };
            match self.world.inventory.folders.get(&note.parent).map(|f| f.state) {
                Some(FetchState::Fetched) => {
                    self.ao_ui.import_folder = None;
                    self.ao_ui.import = Some(item);
                    if self.demo && item == crate::ao::demo::NOTECARD {
                        self.ao_import_result(item, Ok(crate::ao::demo::NOTECARD_TEXT.as_bytes().to_vec()));
                    } else {
                        self.send(NetCommand::PreviewInventoryItem(note));
                    }
                }
                Some(FetchState::Failed) | None => {
                    self.ao_ui.import_folder = None;
                    self.ao_ui.message = aurora_i18n::tr!("ao-fetch-failed").into();
                }
                _ => self.world.inventory.request(note.parent),
            }
        }
    }

    /// Apply the AO state a worn attachment sent through OpenCollar or
    /// LockMeister (FSLSLBridge::lslToViewer, indra/newview/fslslbridge.cpp).
    /// Firestorm pauses or resumes the overrider and its standing poses; it
    /// never changes the account's own "Enable AO" choice, and it does
    /// nothing while the AO is off.
    pub(super) fn apply_scripted_ao(&mut self, state: crate::world::bridge::ScriptedAo) {
        let enabled = self
            .settings
            .ao
            .accounts
            .get(&self.world.agent_id)
            .is_some_and(|account| account.enabled);
        log::info!(
            "Animation Overrider: scripted {state:?} enabled={enabled} paused={} stands={}",
            self.ao_runtime.paused,
            self.ao_runtime.stands
        );
        if !enabled {
            log::info!("Animation Overrider: scripted {state:?} ignored (AO off)");
            return;
        }
        let paused = state.paused();
        let stands = state.stands();
        let paused_changed = paused.is_some_and(|paused| self.ao_runtime.paused != paused);
        let stands_changed = stands.is_some_and(|stands| self.ao_runtime.stands != stands);
        if let Some(paused) = paused {
            self.ao_runtime.paused = paused;
        }
        if let Some(stands) = stands {
            self.ao_runtime.stands = stands;
        }
        if paused_changed || stands_changed {
            log::info!(
                "Animation Overrider: scripted {state:?} applied (paused={}, stands={})",
                self.ao_runtime.paused,
                self.ao_runtime.stands
            );
            let message = if paused_changed {
                if self.ao_runtime.paused {
                    aurora_i18n::tr!("ao-scripted-paused")
                } else {
                    aurora_i18n::tr!("ao-scripted-resumed")
                }
            } else if self.ao_runtime.stands {
                aurora_i18n::tr!("ao-scripted-stands-resumed")
            } else {
                aurora_i18n::tr!("ao-scripted-stands-paused")
            };
            // Firestorm's FSAOScriptedNotification is a transient notify tip,
            // replaced by the next state change and never kept in the bell.
            if self.settings.scripted_ao_notice {
                self.world.notifications.scripted_ao(aurora_i18n::tr!("ao-title"), message);
            }
        }
    }

    pub(super) fn update_ao(&mut self, now: Instant) {
        self.scene.ground_feet_native_stand = false;
        self.scene.ground_feet_own_moving = false;
        if self.world.teleporting || !self.world.movement_complete {
            return;
        }
        let (enabled, selected) = self
            .settings
            .ao
            .accounts
            .get(&self.world.agent_id)
            .map_or((false, Uuid::nil()), |a| (a.enabled, a.selected));
        // (with Aurora's movement, the walk or the stop of the keys first)
        let raw = self.world.own_signals();
        let anchor_hold = self.native_anchor.standing_since(self.world.agent.ground_sit);
        // Preference/set changes release physics first. Retain the verified
        // set until stand-up is acknowledged, including with the AO disabled.
        let set = anchor_hold
            .filter(|_| self.native_anchor.owns_sit())
            .and(self.anchor_pose.as_ref().map(|(_, set)| set))
            .or_else(|| self.ao_catalog.selected(selected));
        let on_object = self
            .world
            .objects
            .index_of_uuid(&self.world.agent_id)
            .and_then(|i| self.world.objects.get(i))
            .is_some_and(|o| o.parent_id != 0);
        let water = self.world.main_water_height();
        let mut swim_input = self.input;
        swim_input.run |= self.always_run;
        if self.demo
            && let Some(sample) = crate::ao::water_demo::trajectory_input(self.frame_count)
        {
            swim_input = sample;
        }
        if self.camera.mouselook() {
            swim_input.strafe_left |= swim_input.turn_left;
            swim_input.strafe_right |= swim_input.turn_right;
        }
        let frame = runtime::Frame {
            raw,
            moving: self.world.own_motion_moving(),
            run_hold: self
                .movement_runtime
                .run_start
                .map(|start| crate::world::PlayingAnimation::from_signal(crate::ao::State::Running.motion(), 0, start, None)),
            native_running: self.movement_runtime.native_running,
            enabled,
            swim_hold: self.movement_runtime.swim_signal(now, &swim_input),
            water_walk_hold: self
                .movement_runtime
                .water_walk
                .signal(now)
                .filter(|_| !self.world.agent.is_sitting() && !on_object),
            anchor_hold: anchor_hold
                .map(|start| crate::world::PlayingAnimation::from_signal(crate::ao::State::Standing.motion(), 0, start, None)),
            swim_outro: self.movement_runtime.water_jump.outro(),
            mouselook: self.camera.mouselook(),
            on_object,
            seat_animations: self.world.seat_has_animations(),
            underwater: self.world.agent.position.z < water,
            region: self.world.main_region,
        };
        let anims = &mut self.scene.anims;
        self.ao_runtime.prefetch(
            set.filter(|_| enabled || frame.swim_hold.is_some()),
            self.world.inventory.generation,
            |id| {
                anims.get(id);
            },
        );
        let (pose, mut commands) = {
            // The callbacks run sequentially. Borrow only around each streamer
            // lookup; easing is queried only while an anchor handover is active.
            let stream = std::cell::RefCell::new(&mut *anims);
            self.ao_runtime.update_with_easing(
                set,
                frame,
                now,
                |id| stream.borrow_mut().get(id).is_some(),
                |id| {
                    stream
                        .borrow_mut()
                        .get(id)
                        .and_then(|a| std::time::Duration::try_from_secs_f32(a.anim.ease_in.clamp(0.0, 60.0)).ok())
                },
                |len| ((Uuid::new_v4().as_u128() >> 64) as usize) % len.max(1),
            )
        };
        commands.extend(
            self.ao_runtime
                .reconcile_loops(raw, now, |id| anims.get(id).is_some_and(|a| a.anim.loop_range().is_some())),
        );
        // A simulator ground sit can render as the verified standing group.
        // Only our owned anchor with its system sit actually masked qualifies;
        // manual ground sits and chairs keep their ordinary seated treatment.
        self.scene.ground_feet_native_stand = anchor_hold.is_some()
            && self.native_anchor.owns_sit()
            && self.world.agent.ground_sit
            && !on_object
            && self.ao_runtime.current == Some(crate::ao::State::Standing)
            && !pose.iter().any(|a| a.id == crate::ao::State::GroundSit.motion());
        self.scene.ground_feet_own_moving = self.input.forward
            || self.input.back
            || self.input.strafe_left
            || self.input.strafe_right
            || matches!(
                self.ao_runtime.current,
                Some(crate::ao::State::Walking | crate::ao::State::Running | crate::ao::State::CrouchWalk)
            );
        self.world.ao_pose = Some(pose);
        // After a teleport to another region the pose follows the AO at once,
        // but what it sends waits for that region's first list of our
        // animations: sent earlier, the stops reach a region that does not
        // play the animations yet and are lost (#2700).
        if self.world.awaiting_own_animations(now) {
            runtime::hold_changes(&mut self.ao_held_changes, commands);
            self.save_ao_choices();
            return;
        }
        if !self.ao_held_changes.is_empty() {
            let mut held = std::mem::take(&mut self.ao_held_changes);
            runtime::hold_changes(&mut held, commands);
            commands = held;
        }
        for (anim, start) in &commands {
            log::debug!("AO animation {} {anim}", if *start { "start" } else { "stop" });
        }
        if !commands.is_empty() {
            self.send(NetCommand::AgentAnimationChanges { changes: commands });
        }
        self.save_ao_choices();
    }

    pub(super) fn save_ao_choices(&mut self) {
        let selected = self
            .settings
            .ao
            .accounts
            .get(&self.world.agent_id)
            .map_or(Uuid::nil(), |a| a.selected);
        if let Some(choices) = self.ao_runtime.take_choices(self.ao_catalog.selected(selected)) {
            self.settings.ao.accounts.entry(self.world.agent_id).or_default().animations = choices;
            if !self.demo {
                self.settings.save();
            }
        }
    }

    pub(super) fn apply_ao_action(&mut self, action: Action) {
        match action {
            Action::Preferences | Action::MovementPreferences => {
                if !self.demo {
                    self.settings.save();
                }
            }
            Action::Reload => {
                if !self.ao_ui.busy() {
                    self.ao_bootstrap = Default::default();
                    self.ao_missing.clear();
                    self.ao_ui.message.clear();
                    self.ao_catalog.reload(&mut self.world.inventory);
                }
            }
            Action::Import(item) => {
                if self.ao_ui.busy() {
                    return;
                }
                if let Some(note) = self.world.inventory.items.get(&item).filter(|it| it.asset_type == 7) {
                    if crate::world::inventory::actions::held(&self.world.inventory, note) & crate::world::inventory::actions::COPY == 0 {
                        self.ao_ui.message = aurora_i18n::tr!("app-inventory-you-are-not-allowed-to-read-this-content").into();
                        return;
                    }
                    self.world.inventory.request(note.parent);
                    self.ao_ui.import_folder = Some(item);
                    self.ao_ui.message.clear();
                }
            }
            Action::Create(set) => match inventory::create(&self.world.inventory, &self.ao_catalog, &set) {
                Ok((change, id)) => self.apply_ao_action(Action::Edit(change, Some(id))),
                Err(reason) => self.ao_ui.message = reason,
            },
            Action::Migrate => {
                if self.ao_ui.busy() {
                    return;
                }
                let writable = crate::ao::bootstrap::Bootstrap::writable(&self.world);
                let Some(migration) = self.ao_ui.migration.as_mut() else { return };
                self.ao_catalog.refresh(&mut self.world.inventory);
                migration.refresh(&mut self.world.inventory, writable);
                match migration.plan(&self.world.inventory, &self.ao_catalog) {
                    Ok((change, id)) => {
                        self.ao_ui.migration = None;
                        self.apply_ao_action(Action::Edit(change, Some(id)));
                    }
                    Err(reason) => migration.message = reason,
                }
            }
            Action::ReloadMigration => {
                if !self.ao_ui.busy()
                    && let Some(migration) = self.ao_ui.migration.as_mut()
                {
                    for id in &migration.source.missing {
                        self.ao_missing.remove(id);
                    }
                    migration.source.reload(&mut self.world.inventory);
                    migration.message.clear();
                }
            }
            Action::FinishRecovery(recovery) => match inventory::finish_recovery(&self.world.inventory, recovery) {
                Ok(change) => self.apply_ao_action(Action::Edit(change, None)),
                Err(reason) => self.ao_ui.message = reason,
            },
            Action::ShowInInventory(id) => {
                self.inventory_ui.show_folder(&self.world.inventory, id);
                crate::ui::widgets::open_floater(&self.egui_ctx, "inventory", &mut self.panels.inventory);
            }
            Action::Edit(change, select) => self.queue_ao_edit(change, select, None),
            Action::EditContainer(change, target) => self.queue_ao_edit(change, None, Some(target)),
        }
    }

    fn queue_ao_edit(
        &mut self,
        change: aurora_net::inventory::operations::Mutation,
        select: Option<Uuid>,
        editor: Option<crate::ui::ao::EditorTarget>,
    ) {
        if self.ao_ui.busy() {
            return;
        }
        let protected = &self.settings.inventory.protected;
        let existing: Vec<_> = change
            .refresh
            .iter()
            .copied()
            .filter(|id| self.world.inventory.folders.contains_key(id))
            .collect();
        if !inventory::editable(&self.world.inventory, &change, protected) {
            self.ao_ui.message = aurora_i18n::tr!("ao-protected").into();
            return;
        }
        let request = Uuid::new_v4();
        self.ao_ui.pending = Some(Pending {
            request,
            refresh: existing,
            select,
            editor,
        });
        self.ao_ui.message.clear();
        self.send(NetCommand::EditInventory { request, change });
    }

    pub(super) fn ao_inventory_result(&mut self, result: Result<aurora_net::inventory::operations::Reply, String>) {
        let Some(pending) = self.ao_ui.pending.take() else {
            return;
        };
        match result {
            Ok(reply) => {
                self.world.inventory.remove(&reply.removed);
                self.world.inventory.apply(reply.contents);
                // A set made (new, duplicated, imported, brought over) opens in
                // the window to edit, as FloaterAO selects it; it plays only
                // once "Use this set" is pressed, or when no set was in use.
                if let Some(id) = pending.select.and_then(|id| reply.created.get(&id).copied()) {
                    self.ao_ui.editing = Some(id);
                    let account = self.settings.ao.accounts.entry(self.world.agent_id).or_default();
                    // (the catalogue is still the one before this reply: a set
                    // plays by default, or as the first, even with no id saved)
                    if self.ao_catalog.selected(account.selected).is_none() {
                        account.selected = id;
                        if !self.demo {
                            self.settings.save();
                        }
                    }
                }
                self.ao_catalog.invalidate();
                self.ao_catalog.refresh(&mut self.world.inventory);
                if let Some(target) = pending.editor
                    && self.ao_ui.finish_editor(target, &reply.created)
                    && let Some(set) = self.ao_catalog.sets.iter().find(|s| s.id == target.set)
                    && let Some(config) = set.states.get(&target.state)
                    && let Some(index) = config.steps.iter().position(|s| s.group && Some(s.id) == self.ao_ui.container)
                {
                    self.ao_runtime.choose(target.state, config.folder, index);
                }
                self.ao_ui.note_saved();
                self.ao_ui.reset_cycle();
            }
            Err(reason) => {
                self.ao_ui.message = reason;
                self.ao_ui.drop_moves();
                // AIS can fail after some operations succeeded. Reload the
                // server's state; never replay a possibly completed creation.
                for id in pending.refresh {
                    if let Some(f) = self.world.inventory.folders.get_mut(&id) {
                        f.state = FetchState::Unknown;
                    }
                    self.world.inventory.request(id);
                }
            }
        }
        self.ao_catalog.invalidate();
    }

    pub(super) fn ao_import_result(&mut self, item: Uuid, result: Result<Vec<u8>, String>) {
        self.ao_ui.import = None;
        let parsed = result
            .and_then(|data| crate::world::inventory::preview::text(7, &data))
            .and_then(|(text, _)| inventory::import(&self.world.inventory, item, &text));
        match parsed {
            Ok((mut set, warnings)) => {
                set.default = self.ao_catalog.sets.is_empty();
                self.ao_ui.warnings = warnings;
                self.apply_ao_action(Action::Create(set));
            }
            Err(reason) => self.ao_ui.message = reason,
        }
    }
}
