// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llcompilequeue.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The app's side of a recompile (`build::recompile`): the scripts the
//! selection's queue lists, with their rights; what the recompile asks for,
//! sent through the same commands as the script editor's (the running
//! state, the experience, the text, an include, the save), every right
//! checked again when it is sent; and the answers to its own requests,
//! taken before the editors see them. The window's buttons open a script
//! (with its compile errors, so that a click goes to the line) or run the
//! failures again. One window holds every recompile, its objects a tree:
//! the right-click menu adds an object to it, an object's own buttons run
//! it again or take it out, and every run of an object lists its contents
//! afresh. The window is found by its `slot`, as each queue has one.

use super::*;
use crate::build::recompile::{Candidate, Need, Outcome, Recompile, Redo, Revision};
use crate::ui::script_queue::QueueEvent;
use aurora_net::build::BuildCmd;
use aurora_net::scripts::{ScriptSaved, ScriptTarget};
use uuid::Uuid;

impl App {
    fn recompile_ref(&self, slot: usize) -> Option<&Recompile> {
        self.object_menu.queues.iter().find(|w| w.slot == slot)?.recompile.as_ref()
    }

    fn recompile_mut(&mut self, slot: usize) -> Option<&mut Recompile> {
        self.object_menu.queues.iter_mut().find(|w| w.slot == slot)?.recompile.as_mut()
    }

    /// One frame of the recompile: the scripts listed since the last one
    /// join it, then what it asks for is sent. The recompile stays in its
    /// place while sending: the demo answers a command at once.
    pub(super) fn recompile_step(&mut self, slot: usize, found: Vec<(Uuid, String, Vec<(Uuid, String)>)>, missed: Vec<Uuid>) {
        let Some(r) = self.recompile_mut(slot) else { return };
        for id in missed {
            r.missed(id);
        }
        // listed while a script of theirs was saving: once more
        let relist = std::mem::take(&mut r.relist);
        if let Some(w) = self.object_menu.queues.iter_mut().find(|w| w.slot == slot) {
            for (id, name) in relist {
                w.queue.add(id, name);
            }
        }
        for (object, name, scripts) in found {
            log::info!(
                "recompile: \"{name}\" ({object}) listed with {} script(s), serial {:?}",
                scripts.len(),
                self.build.contents.objects.get(&object).map(|i| i.serial)
            );
            let candidates: Vec<Candidate> = scripts
                .into_iter()
                .map(|(item, script)| {
                    let target = ScriptTarget { object, item };
                    let info = self.script_info(target);
                    // GetMetadata: the script's experience can be read
                    // (FIRE-17688: without it, none)
                    let experiences = info
                        .as_ref()
                        .and_then(|i| self.world.regions.get(&i.handle))
                        .is_some_and(|r| r.caps.contains_key("GetMetadata"));
                    Candidate {
                        target,
                        object: name.clone(),
                        name: script,
                        flags: info.as_ref().map_or(0, |i| i.flags),
                        can_edit: info.as_ref().is_some_and(|i| i.can_edit),
                        experiences,
                    }
                })
                .collect();
            if let Some(r) = self.recompile_mut(slot) {
                r.listed(object, candidates);
            }
        }
        let running = &self.build.contents.running;
        let editors = &self.script_editors;
        let window = self.object_menu.queues.iter_mut().find(|w| w.slot == slot);
        let needs = match window.and_then(|w| w.recompile.as_mut()) {
            Some(r) => {
                r.set_settings(&self.settings.script_editor);
                // a script its editor is saving waits for that save: read
                // before it, its text would take the place of the newer one
                r.poll(Instant::now(), |t| {
                    running.get(&(t.object, t.item)).filter(|_| !editors.saving(t)).map(|(on, _)| *on)
                })
            }
            None => return,
        };
        for need in needs {
            self.recompile_send(slot, need);
        }
    }

    /// The script being worked on ends with `reason`.
    fn recompile_abandon(&mut self, slot: usize, reason: String) {
        if let Some(r) = self.recompile_mut(slot) {
            r.abandon(reason);
        }
    }

    /// The revision of a script as known now.
    fn script_revision(&self, target: ScriptTarget, info: &scripts::ScriptInfo) -> Revision {
        Revision {
            asset: info.asset,
            saves: self.build.contents.editor_saves(target.object, &info.name),
        }
    }

    /// The script being worked on was saved or replaced since it was read:
    /// its running state, its experience and its text are asked again.
    fn recompile_read_again(&mut self, slot: usize, target: ScriptTarget) {
        log::info!(
            "recompile: item {} of object {} changed since it was read: read again",
            target.item,
            target.object
        );
        if let Some(r) = self.recompile_mut(slot) {
            r.start_over(Instant::now());
        }
        self.recompile_send(slot, Need::AskRunning(target));
    }

    fn recompile_send(&mut self, slot: usize, need: Need) {
        let no_permission = || aurora_i18n::tr!("script-no-permission").to_string();
        match need {
            Need::Relist(object) => {
                log::info!("recompile: no running state yet for a script of object {object}: its contents are listed again");
                if let Some(idx) = self.world.objects.index_of_uuid(&object) {
                    self.build.refresh_contents(&self.world, idx);
                }
            }
            Need::ListSaved(object) => {
                log::info!("recompile: object {object} has its results: its contents are listed for its saves' item ids");
                if let Some(idx) = self.world.objects.index_of_uuid(&object) {
                    self.build.refresh_contents(&self.world, idx);
                    self.flush_build();
                }
            }
            Need::AskRunning(target) => {
                let Some(info) = self.script_info(target) else {
                    self.recompile_abandon(slot, no_permission());
                    return;
                };
                // the answer of this ask, not an older one
                self.build.contents.running.remove(&(target.object, target.item));
                self.send(NetCommand::Build(BuildCmd::GetScriptRunning {
                    handle: info.handle,
                    object_id: target.object,
                    item_id: target.item,
                }));
            }
            Need::Experiences { request, target } => match self.script_info(target) {
                Some(info) => {
                    let now = self.script_revision(target, &info);
                    if let Some(r) = self.recompile_mut(slot)
                        && !r.reading(request, now)
                    {
                        self.recompile_read_again(slot, target);
                        return;
                    }
                    self.send(NetCommand::LoadScriptExperiences {
                        request,
                        target,
                        handle: info.handle,
                    })
                }
                None => self.recompile_abandon(slot, no_permission()),
            },
            Need::Load { request, target } => match self.script_info(target).filter(|i| i.can_read) {
                Some(info) => {
                    // saved since its experience was asked: that one may be
                    // the older save's
                    let now = self.script_revision(target, &info);
                    if let Some(r) = self.recompile_mut(slot)
                        && !r.reading(request, now)
                    {
                        self.recompile_read_again(slot, target);
                        return;
                    }
                    self.send(NetCommand::LoadScript {
                        request,
                        target,
                        handle: info.handle,
                        owner: info.owner,
                        asset: info.asset,
                    })
                }
                None => self.recompile_abandon(slot, no_permission()),
            },
            Need::Include { request, name } => match self.find_include(&name) {
                Ok((target, info, asset)) => {
                    if let Some(r) = self.recompile_mut(slot) {
                        r.include_asset(request, asset);
                    }
                    self.send(NetCommand::LoadScript {
                        request,
                        target,
                        handle: info.handle,
                        owner: info.owner,
                        asset: info.asset,
                    });
                }
                Err(reason) => {
                    if let Some(r) = self.recompile_mut(slot) {
                        r.loaded(request, Err(reason), Instant::now());
                    }
                }
            },
            Need::Save {
                request,
                target,
                mut options,
                source,
            } => {
                // LLLiveLSLEditor::saveIfNeeded: a locked attachment's
                // scripts are not saved, as from the editor
                if !self.world.rlva_can_save_script(target.object) {
                    self.recompile_abandon(slot, aurora_i18n::tr!("rlva-blocked").into());
                    return;
                }
                match self.script_info(target).filter(|i| i.can_edit) {
                    Some(info) => {
                        // Saved since it was read, by its editor or as a new
                        // listing tells, or another script under its name:
                        // the text read is not to take the place of the
                        // newer one. The grid has no such check: a change
                        // this viewer has not heard of is still lost.
                        let now = self.script_revision(target, &info);
                        if self.script_editors.saving(target) || self.recompile_ref(slot).is_some_and(|r| r.outdated(request, now)) {
                            self.recompile_read_again(slot, target);
                            return;
                        }
                        // started or stopped since it was asked (a Run or
                        // Stop not confirmed yet included, its editor's or
                        // the contents', whichever was asked last)
                        let asked = latest_running(
                            self.script_editors.running_intent(target),
                            self.build.script_running_asked(target.object, target.item),
                        );
                        if let Some(on) = asked.or_else(|| self.build.script_running_wanted(target.object, target.item)) {
                            options.running = on;
                        }
                        log::info!(
                            "recompile: saving item {} of object {} for {:?}",
                            target.item,
                            target.object,
                            options.compile
                        );
                        self.send(NetCommand::SaveScript {
                            request,
                            target,
                            handle: info.handle,
                            options,
                            source,
                        })
                    }
                    None => self.recompile_abandon(slot, no_permission()),
                }
            }
        }
    }

    /// A script's text or an include's, when the recompile asked for it.
    pub(super) fn recompile_loaded(&mut self, request: Uuid, result: &Result<String, String>) -> bool {
        self.object_menu
            .queues
            .iter_mut()
            .filter_map(|w| w.recompile.as_mut())
            .find(|r| r.owns(request))
            .is_some_and(|r| r.loaded(request, result.clone(), Instant::now()))
    }

    /// A save's answer, when it was the recompile's. Firestorm's queue
    /// only reports it (LLFloaterCompileQueue::finishLSLUpload): no listing
    /// of the contents, no GetScriptRunning, where an editor's save asks
    /// both (`script_asset_saved`). The new asset is kept on the listed
    /// item, and the object's contents are listed once when its last
    /// script has its result, for the item ids its saves gave. A script
    /// open in an editor has its running state asked, as the editor's own
    /// save does: the listing asks it only for its first scripts.
    pub(super) fn recompile_saved(&mut self, request: Uuid, target: ScriptTarget, result: &Result<ScriptSaved, String>) -> bool {
        let mut finished = None;
        let mut compile = None;
        let revision = self.script_info(target).map(|i| self.script_revision(target, &i));
        for r in self
            .object_menu
            .queues
            .iter_mut()
            .filter_map(|w| w.recompile.as_mut())
            .chain(self.object_menu.held.iter_mut())
        {
            // its editor saved it again before this answer came: that save's
            // target and asset stand
            let newer = result
                .as_ref()
                .is_ok_and(|saved| revision.is_some_and(|now| r.superseded(request, now, saved.asset)));
            let target_of_save = r.compiles_for(request).filter(|_| !newer);
            if r.saved(request, result) {
                compile = target_of_save;
                finished = Some(r.object_finished(target.object));
                break;
            }
        }
        self.object_menu.held.retain(|r| r.waiting());
        let Some(finished) = finished else { return false };
        match result {
            Ok(saved) => log::info!(
                "recompile: item {} of object {} saved, {}",
                target.item,
                target.object,
                if saved.compiled { "compiled" } else { "failed to compile" }
            ),
            Err(reason) => log::warn!("recompile: item {} of object {} not saved: {reason}", target.item, target.object),
        }
        if let Ok(saved) = result {
            if let Some(compile) = compile {
                self.script_editors.recompiled(target, compile);
            }
            if target.object.is_nil() {
                self.script_asset_saved(target, saved);
            } else {
                if compile.is_some()
                    && let Some(item) = self
                        .build
                        .contents
                        .objects
                        .get_mut(&target.object)
                        .and_then(|inv| inv.items.iter_mut().find(|it| it.item_id == target.item))
                {
                    item.asset_id = saved.asset;
                }
                if self.script_editors.holds(target)
                    && let Some(handle) = self
                        .world
                        .objects
                        .index_of_uuid(&target.object)
                        .and_then(|idx| self.world.objects.get(idx))
                        .map(|o| o.key.region)
                {
                    self.send(NetCommand::Build(BuildCmd::GetScriptRunning {
                        handle,
                        object_id: target.object,
                        item_id: target.item,
                    }));
                }
            }
        }
        if finished
            && !target.object.is_nil()
            && let Some(idx) = self.world.objects.index_of_uuid(&target.object)
        {
            self.build.refresh_contents(&self.world, idx);
            self.flush_build();
        }
        true
    }

    /// The saves let go by closed windows whose answer never came are given
    /// up after a while, and their recompile with them.
    pub(super) fn recompile_expire_held(&mut self) {
        if self.object_menu.held.is_empty() {
            return;
        }
        let now = Instant::now();
        self.object_menu.held.retain_mut(|r| r.expire_let_go(now));
    }

    /// A script's experiences, when the recompile asked for them.
    pub(super) fn recompile_experiences(&mut self, request: Uuid, result: &aurora_net::scripts::experiences::ScriptExperiences) -> bool {
        self.object_menu
            .queues
            .iter_mut()
            .filter_map(|w| w.recompile.as_mut())
            .find(|r| r.owns(request))
            .is_some_and(|r| r.experiences(request, result.clone(), Instant::now()))
    }

    /// A listing of an object's contents: the recompile's rows of that
    /// object follow their scripts, as a save lists a script under another
    /// item id (seen on the grid on 2026-12-02); a row whose script cannot
    /// be told (gone, or its name twice) keeps its item.
    pub(super) fn recompile_follow(&mut self, object: Uuid) {
        let Some(inv) = self.build.contents.objects.get(&object) else {
            return;
        };
        let scripts: Vec<(Uuid, &str)> = inv
            .items
            .iter()
            .filter(|it| it.asset_type == 10)
            .map(|it| (it.item_id, it.name.as_str()))
            .collect();
        let rows = self
            .object_menu
            .queues
            .iter_mut()
            .filter_map(|w| w.recompile.as_mut())
            .flat_map(|r| r.rows.iter_mut());
        for row in rows.filter(|row| row.target.object == object) {
            if let Some(item) = crate::build::recompile::find_again(row.target.item, &row.script, scripts.iter().copied())
                && item != row.target.item
            {
                log::info!(
                    "recompile: \"{}\" of object {} follows its new item {} (was {})",
                    row.script,
                    object,
                    item,
                    row.target.item
                );
                row.target.item = item;
            }
        }
    }

    /// An object of the window in `slot` waits for a fresh listing of its
    /// contents, then is recompiled for `compile` (all of it, or its
    /// failures).
    pub(super) fn recompile_queue(&mut self, slot: usize, id: Uuid, name: String, compile: aurora_net::scripts::CompileTarget, redo: Redo) {
        let linkset = self.recompile_linkset(id);
        let Some(w) = self.object_menu.queues.iter_mut().find(|w| w.slot == slot) else {
            return;
        };
        let Some(r) = w.recompile.as_mut() else { return };
        r.queue_object(id, name.clone(), compile, redo);
        if let Some((root, root_name)) = linkset {
            r.set_linkset(id, root, root_name);
        }
        w.queue.add(id, name);
    }

    /// The root of the prim's linkset (an attachment's stops at the
    /// avatar) and its name, for the window's tree.
    pub(super) fn recompile_linkset(&self, id: Uuid) -> Option<(Uuid, String)> {
        let w = &self.world;
        let idx = w.objects.index_of_uuid(&id)?;
        let root = w.objects.get(crate::build::root_of(w, idx))?.full_id;
        let name = self
            .build
            .props
            .get(&root)
            .or_else(|| self.interactions.props.get(&root))
            .map(|p| p.name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| aurora_i18n::tr!("common-object").to_string());
        Some((root, name))
    }

    /// The objects of the window with failures, and their targets.
    fn recompile_failing(&self, slot: usize, only: Option<Uuid>) -> Vec<(Uuid, String, aurora_net::scripts::CompileTarget)> {
        let Some(r) = self.recompile_ref(slot) else { return Vec::new() };
        r.objects
            .iter()
            .filter(|o| only.is_none_or(|id| id == o.id))
            .filter(|o| {
                r.object_rows(o.id)
                    .any(|(_, row)| row.outcome.as_ref().is_some_and(Outcome::retryable))
            })
            .map(|o| (o.id, o.name.clone(), o.compile))
            .collect()
    }

    /// The buttons of the window in `slot`.
    pub(super) fn recompile_events(&mut self, slot: usize, events: Vec<QueueEvent>) {
        for event in events {
            match event {
                QueueEvent::Open(row) => self.recompile_open(slot, row),
                QueueEvent::OpenFailed => {
                    let failed: Vec<u64> = self
                        .recompile_ref(slot)
                        .into_iter()
                        .flat_map(|r| r.rows.iter())
                        .filter(|row| matches!(row.outcome, Some(Outcome::Failed { .. })))
                        .map(|row| row.id)
                        .collect();
                    for row in failed {
                        self.recompile_open(slot, row);
                    }
                }
                // every object, for the window's target
                QueueEvent::Recompile(target) => {
                    let Some(r) = self.recompile_mut(slot) else { continue };
                    r.target = target;
                    let objects: Vec<(Uuid, String)> = r.objects.iter().map(|o| (o.id, o.name.clone())).collect();
                    for (id, name) in objects {
                        self.recompile_queue(slot, id, name, target, Redo::All);
                    }
                }
                QueueEvent::RetryFailed => {
                    for (id, name, compile) in self.recompile_failing(slot, None) {
                        self.recompile_queue(slot, id, name, compile, Redo::Failed);
                    }
                }
                // its own target: its failures if it has some, else all
                QueueEvent::RecompileObject(id, None) => {
                    let failing = self.recompile_failing(slot, Some(id));
                    let Some(o) = self.recompile_ref(slot).and_then(|r| r.objects.iter().find(|o| o.id == id)) else {
                        continue;
                    };
                    let (name, compile) = (o.name.clone(), o.compile);
                    let redo = if failing.is_empty() { Redo::All } else { Redo::Failed };
                    self.recompile_queue(slot, id, name, compile, redo);
                }
                QueueEvent::RecompileObject(id, Some(target)) => {
                    let Some(name) = self
                        .recompile_ref(slot)
                        .and_then(|r| r.objects.iter().find(|o| o.id == id))
                        .map(|o| o.name.clone())
                    else {
                        continue;
                    };
                    self.recompile_queue(slot, id, name, target, Redo::All);
                }
                QueueEvent::RemoveObject(id) => {
                    let Some(w) = self.object_menu.queues.iter_mut().find(|w| w.slot == slot) else {
                        continue;
                    };
                    w.queue.remove(id);
                    if let Some(r) = w.recompile.as_mut() {
                        r.remove_object(id);
                    }
                }
            }
        }
    }

    /// Opens a script of the recompile, with its compile errors. A
    /// script in an object waits for a fresh listing of the object's
    /// contents: the row's item is from the listing the recompile started
    /// from, and an item listed since under another id would be asked for
    /// by an id the simulator no longer knows (no text, no experience, no
    /// running state).
    fn recompile_open(&mut self, slot: usize, row: u64) {
        let Some((target, script)) = self
            .recompile_ref(slot)
            .and_then(|r| r.row(row))
            .map(|r| (r.target, r.script.clone()))
        else {
            return;
        };
        if target.object.is_nil() {
            self.recompile_open_now(slot, row, target);
            return;
        }
        let Some(idx) = self.world.objects.index_of_uuid(&target.object) else {
            log::warn!("recompile: object {} of a script to open is gone", target.object);
            self.world.system_notice(
                aurora_i18n::tr!("script-queue-open-gone"),
                crate::world::notice_topics::Topic::Items,
            );
            return;
        };
        self.build.refresh_contents(&self.world, idx);
        let asked = self.build.contents.objects.get(&target.object).and_then(|i| i.requested);
        self.object_menu.opening.retain(|o| (o.slot, o.row) != (slot, row));
        self.object_menu.opening.push(Opening {
            slot,
            row,
            object: target.object,
            script,
            asked,
            retried: false,
            since: Instant::now(),
        });
    }

    /// The scripts waiting for their object's contents, opened once the
    /// listing asked for has come.
    pub(super) fn recompile_opening(&mut self) {
        if self.object_menu.opening.is_empty() {
            return;
        }
        let now = Instant::now();
        for mut o in std::mem::take(&mut self.object_menu.opening) {
            // a run of the object made its rows again, with new ids: the
            // script is found again by its name
            if self.recompile_ref(o.slot).and_then(|r| r.row(o.row)).is_none() {
                match self.recompile_ref(o.slot).and_then(|r| r.find_row(o.object, &o.script)) {
                    Some(row) => o.row = row,
                    None if self
                        .recompile_ref(o.slot)
                        .is_some_and(|r| r.objects.iter().any(|ob| ob.id == o.object))
                        && now.duration_since(o.since) < OPEN_WAIT =>
                    {
                        // its rows are not made yet: still listing
                        self.object_menu.opening.push(o);
                        continue;
                    }
                    None => {
                        log::warn!("recompile: \"{}\" of object {} to open has no row any more", o.script, o.object);
                        self.world.system_notice(
                            aurora_i18n::tr!("script-queue-open-gone"),
                            crate::world::notice_topics::Topic::Items,
                        );
                        continue;
                    }
                }
            }
            let Some(row) = self.recompile_ref(o.slot).and_then(|r| r.row(o.row)) else {
                continue;
            };
            let (target, name) = (row.target, row.script.clone());
            let answered = self
                .build
                .contents
                .objects
                .get(&target.object)
                .filter(|i| i.settled() && i.requested >= o.asked);
            // one that failed leaves the contents listed before: asked once
            // more, then the script opens as it was listed
            if answered.is_some_and(|i| i.listing_failed()) {
                if !o.retried
                    && let Some(idx) = self.world.objects.index_of_uuid(&target.object)
                {
                    self.build.refresh_contents(&self.world, idx);
                    o.asked = self.build.contents.objects.get(&target.object).and_then(|i| i.requested);
                    o.retried = true;
                    self.object_menu.opening.push(o);
                } else {
                    log::warn!(
                        "recompile: the contents of object {} could not be listed; opening the script as listed before",
                        target.object
                    );
                    self.recompile_open_now(o.slot, o.row, target);
                }
                continue;
            }
            let listing = answered.map(|i| {
                i.items
                    .iter()
                    .filter(|it| it.asset_type == 10)
                    .map(|it| (it.item_id, it.name.clone()))
                    .collect::<Vec<_>>()
            });
            let Some(scripts) = listing else {
                if now.duration_since(o.since) < OPEN_WAIT {
                    self.object_menu.opening.push(o);
                } else {
                    log::warn!(
                        "recompile: no fresh contents of object {} within {} s; opening the script as listed before",
                        target.object,
                        OPEN_WAIT.as_secs()
                    );
                    self.recompile_open_now(o.slot, o.row, target);
                }
                continue;
            };
            let found = crate::build::recompile::find_again(target.item, &name, scripts.iter().map(|(id, n)| (*id, n.as_str())));
            match found {
                Some(item) => {
                    let found = ScriptTarget {
                        object: target.object,
                        item,
                    };
                    if item != target.item {
                        log::info!(
                            "recompile: \"{name}\" of object {} is listed under another item now ({} was {})",
                            target.object,
                            item,
                            target.item
                        );
                        if let Some(row) = self.recompile_mut(o.slot).and_then(|r| r.row_mut(o.row)) {
                            row.target = found;
                        }
                    }
                    self.recompile_open_now(o.slot, o.row, found);
                }
                None => {
                    log::warn!("recompile: \"{name}\" is no longer in object {}", target.object);
                    self.world.system_notice(
                        aurora_i18n::tr!("script-queue-open-gone"),
                        crate::world::notice_topics::Topic::Items,
                    );
                }
            }
        }
    }

    fn recompile_open_now(&mut self, slot: usize, row: u64, target: ScriptTarget) {
        let report = self.recompile_ref(slot).and_then(|r| r.row(row)).and_then(|r| match &r.outcome {
            Some(Outcome::Failed { errors, .. }) => Some((errors.clone(), r.uploaded.clone())),
            _ => None,
        });
        self.open_script(target);
        if let Some((errors, uploaded)) = report {
            self.script_editors.report_errors(target, errors, uploaded);
        }
    }
}

/// The running state asked last, of the editor's (without a time when it is
/// only the state from before a failed compile) and the contents'.
fn latest_running(editor: Option<(bool, Option<Instant>)>, contents: Option<(bool, Instant)>) -> Option<bool> {
    match (editor, contents) {
        (Some((_, at)), Some((on, asked))) if at.is_none_or(|at| at < asked) => Some(on),
        (Some((on, _)), _) => Some(on),
        (None, contents) => contents.map(|(on, _)| on),
    }
}

/// How long Open waits for an object's contents before opening the script
/// as listed before.
const OPEN_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// A script of the recompile to open once its object's contents are
/// listed again: the listing asked for when the button was pressed (an
/// answer to it, or to a request already under way, is fresh enough).
pub(super) struct Opening {
    /// The window of the recompile.
    pub(super) slot: usize,
    /// The row's id ([`crate::build::recompile::Row::id`]).
    row: u64,
    /// The row's object and script, to find it again once a run of the
    /// object has made its rows anew.
    object: Uuid,
    script: String,
    asked: Option<Instant>,
    /// That listing failed and was asked for once more.
    retried: bool,
    since: Instant,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run in one window and Stop in the other, in either order.
    #[test]
    fn the_run_or_stop_asked_last_is_kept() {
        let first = Instant::now();
        let then = first + std::time::Duration::from_secs(1);
        assert_eq!(latest_running(Some((true, Some(first))), Some((false, then))), Some(false));
        assert_eq!(latest_running(Some((true, Some(then))), Some((false, first))), Some(true));
        assert_eq!(latest_running(Some((true, None)), Some((false, first))), Some(false));
        assert_eq!(latest_running(Some((true, None)), None), Some(true));
        assert_eq!(latest_running(None, Some((false, first))), Some(false));
        assert_eq!(latest_running(None, None), None);
    }
}
