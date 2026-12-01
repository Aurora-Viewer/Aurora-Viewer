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
//! failures again.

use super::*;
use crate::build::recompile::{Candidate, Need, Outcome};
use crate::ui::script_queue::QueueEvent;
use aurora_net::build::BuildCmd;
use aurora_net::scripts::{ScriptSaved, ScriptTarget};
use uuid::Uuid;

impl App {
    /// One frame of the recompile: the scripts listed since the last one
    /// join it, then what it asks for is sent. The recompile stays in its
    /// place while sending: the demo answers a command at once.
    pub(super) fn recompile_step(&mut self, found: Vec<(Uuid, String, Vec<(Uuid, String)>)>) {
        if self.object_menu.recompile.is_none() {
            return;
        }
        for (object, name, scripts) in found {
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
            if let Some(r) = self.object_menu.recompile.as_mut() {
                r.add(candidates);
            }
        }
        let running = &self.build.contents.running;
        let needs = match self.object_menu.recompile.as_mut() {
            Some(r) => r.poll(Instant::now(), |t| running.get(&(t.object, t.item)).map(|(on, _)| *on)),
            None => return,
        };
        for need in needs {
            self.recompile_send(need);
        }
    }

    /// The script being worked on ends with `reason`.
    fn recompile_abandon(&mut self, reason: String) {
        if let Some(r) = self.object_menu.recompile.as_mut() {
            r.abandon(reason);
        }
    }

    fn recompile_send(&mut self, need: Need) {
        let no_permission = || aurora_i18n::tr!("script-no-permission").to_string();
        match need {
            Need::AskRunning(target) => {
                let Some(info) = self.script_info(target) else {
                    self.recompile_abandon(no_permission());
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
                Some(info) => self.send(NetCommand::LoadScriptExperiences {
                    request,
                    target,
                    handle: info.handle,
                }),
                None => self.recompile_abandon(no_permission()),
            },
            Need::Load { request, target } => match self.script_info(target).filter(|i| i.can_read) {
                Some(info) => self.send(NetCommand::LoadScript {
                    request,
                    target,
                    handle: info.handle,
                    owner: info.owner,
                    asset: info.asset,
                }),
                None => self.recompile_abandon(no_permission()),
            },
            Need::Include { request, name } => match self.find_include(&name) {
                Ok((target, info, asset)) => {
                    if let Some(r) = self.object_menu.recompile.as_mut() {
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
                    if let Some(r) = self.object_menu.recompile.as_mut() {
                        r.loaded(request, Err(reason), Instant::now());
                    }
                }
            },
            Need::Save {
                request,
                target,
                options,
                source,
            } => {
                // LLLiveLSLEditor::saveIfNeeded: a locked attachment's
                // scripts are not saved, as from the editor
                if !self.world.rlva_can_save_script(target.object) {
                    self.recompile_abandon(aurora_i18n::tr!("rlva-blocked").into());
                    return;
                }
                match self.script_info(target).filter(|i| i.can_edit) {
                    Some(info) => self.send(NetCommand::SaveScript {
                        request,
                        target,
                        handle: info.handle,
                        options,
                        source,
                    }),
                    None => self.recompile_abandon(no_permission()),
                }
            }
        }
    }

    /// A script's text or an include's, when the recompile asked for it.
    pub(super) fn recompile_loaded(&mut self, request: Uuid, result: &Result<String, String>) -> bool {
        self.object_menu
            .recompile
            .as_mut()
            .filter(|r| r.owns(request))
            .is_some_and(|r| r.loaded(request, result.clone(), Instant::now()))
    }

    /// A save's answer, when it was the recompile's: the script's new
    /// asset kept as after an editor's save.
    pub(super) fn recompile_saved(&mut self, request: Uuid, target: ScriptTarget, result: &Result<ScriptSaved, String>) -> bool {
        let ours = self.object_menu.recompile.as_mut().is_some_and(|r| r.saved(request, result));
        if ours && let Ok(saved) = result {
            self.script_asset_saved(target, saved);
        }
        ours
    }

    /// A script's experiences, when the recompile asked for them.
    pub(super) fn recompile_experiences(&mut self, request: Uuid, result: &aurora_net::scripts::experiences::ScriptExperiences) -> bool {
        self.object_menu
            .recompile
            .as_mut()
            .filter(|r| r.owns(request))
            .is_some_and(|r| r.experiences(request, result.clone(), Instant::now()))
    }

    /// The window's buttons.
    pub(super) fn recompile_events(&mut self, events: Vec<QueueEvent>) {
        for event in events {
            match event {
                QueueEvent::Open(row) => self.recompile_open(row),
                QueueEvent::OpenFailed => {
                    let failed: Vec<usize> = self
                        .object_menu
                        .recompile
                        .iter()
                        .flat_map(|r| r.rows.iter().enumerate())
                        .filter(|(_, row)| matches!(row.outcome, Some(Outcome::Failed { .. })))
                        .map(|(i, _)| i)
                        .collect();
                    for row in failed {
                        self.recompile_open(row);
                    }
                }
                QueueEvent::RetryFailed => {
                    if let Some(r) = self.object_menu.recompile.as_mut() {
                        r.retry_failed();
                    }
                }
            }
        }
    }

    /// Opens a script of the recompile, with its compile errors.
    fn recompile_open(&mut self, row: usize) {
        let Some(r) = self.object_menu.recompile.as_ref().and_then(|r| r.rows.get(row)) else {
            return;
        };
        let target = r.target;
        let errors = match &r.outcome {
            Some(Outcome::Failed { errors, .. }) => Some(errors.clone()),
            _ => None,
        };
        self.open_script(target);
        if let Some(errors) = errors {
            self.script_editors.report_errors(target, errors);
        }
    }
}
