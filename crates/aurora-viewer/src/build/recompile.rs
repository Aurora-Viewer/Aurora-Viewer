// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llcompilequeue.cpp, newview/llcompilequeue.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The Recompile Scripts queue (LLFloaterCompileQueue, Firestorm
//! indra/newview/llcompilequeue.cpp, originally LGPL 2.1): every script of
//! the selection's objects, one after the other, fetched and uploaded again
//! for the compile target chosen in the menu (handle_selected_script_action:
//! `compile mono`, `compile lsl`, `compile lua`, `compile lsl-luau`).
//!
//! Per script, as LLFloaterCompileQueue::processScript:
//! - skipped without modify and copy rights ("SkippingPermissions"), and
//!   when its language is not the target's ("SkippingIncompatibleScript":
//!   SLua source only to `luau`, LSL source to the three others);
//! - its associated experience read (GetMetadata) and the script skipped
//!   when it is not one the agent may compile for ("CompileNoExperiencePerm",
//!   GetCreatorExperiences); without the capability (OpenSim, FIRE-17688)
//!   it goes on with none;
//! - its text fetched; with the preprocessor on (Firestorm's
//!   `_NACL_LSLPreprocessor`, the script editor's own setting here), the
//!   original source is read back from its `//start_unprocessed_text`
//!   block and preprocessed again, includes and all
//!   (FSLSLPreprocessor::preprocess_script, then scriptPreprocComplete);
//! - uploaded through UpdateScriptTask with the target, and its compile
//!   errors kept.
//!
//! Deliberate differences, all stricter or kinder to the user:
//! - a script keeps its running state (its ScriptRunningReply, asked first);
//!   Firestorm uploads every script as running (`is_running = true`), which
//!   starts again a script that was stopped on purpose (the human's
//!   decision, 2026-12-01);
//! - the language check also applies with the preprocessor on, which
//!   Firestorm skips there (an LSL script sent to the Lua compiler can
//!   only fail);
//! - an experience that could not be read stops that script instead of
//!   saving it without one, which would drop its experience;
//! - each script is one row with its own result (`Row`), its errors kept as
//!   text that can be copied and its script opened from there (the window,
//!   `ui::script_queue`), where Firestorm only appends lines to a list.

use crate::ui::scripts::preprocessor::{self, Environment, Include, Job};
use crate::ui::scripts::settings::ScriptSettings;
use aurora_net::scripts::experiences::ScriptExperiences;
use aurora_net::scripts::{CompileTarget, ScriptOptions, ScriptSaved, ScriptTarget, is_slua_item};
use std::collections::HashMap;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// QUEUE_INVENTORY_FETCH_TIMEOUT: a step whose answer does not come.
pub const STEP_TIMEOUT: Duration = Duration::from_secs(300);

/// A script of a listed object, with what the app knows of it.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub target: ScriptTarget,
    pub object: String,
    pub name: String,
    /// The item's flags: their low byte is the script's language.
    pub flags: u32,
    /// Copy and modify rights on the script, and modify on its object.
    pub can_edit: bool,
    /// The region answers GetMetadata: the script's experience can be read.
    pub experiences: bool,
}

/// Why a script was not recompiled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Skip {
    Permissions,
    Language,
    /// The name (or id) of the experience the agent may not compile for.
    Experience(String),
}

/// How one script ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Compiled {
        warnings: Vec<String>,
    },
    Failed {
        errors: Vec<String>,
        warnings: Vec<String>,
    },
    Skipped(Skip),
    /// Fetching, preprocessing or saving went wrong, or timed out.
    Error(String),
}

impl Outcome {
    /// Worth another go once the sources are fixed.
    pub fn retryable(&self) -> bool {
        matches!(self, Outcome::Failed { .. } | Outcome::Error(_))
    }
}

/// Where a script stands while it is worked on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Waiting,
    Checking,
    Loading,
    Preprocessing,
    Compiling,
}

/// One script of the queue and its result.
#[derive(Debug, Clone)]
pub struct Row {
    pub target: ScriptTarget,
    pub object: String,
    pub script: String,
    /// Its text went through the preprocessor: compile errors count the
    /// lines of the uploaded (processed) text.
    pub preprocessed: bool,
    pub outcome: Option<Outcome>,
    flags: u32,
    can_edit: bool,
    experiences: bool,
}

impl Row {
    /// The row as plain text, for the clipboard: the script, then its
    /// result, then each error or warning on a line of its own.
    pub fn text(&self, target: CompileTarget) -> String {
        let mut out = format!(
            "{} › {}: {}",
            self.object,
            self.script,
            outcome_label(self.outcome.as_ref(), target)
        );
        if let Some(Outcome::Compiled { warnings } | Outcome::Failed { warnings, .. }) = &self.outcome {
            if let Some(Outcome::Failed { errors, .. }) = &self.outcome {
                for error in errors {
                    out.push_str("\n    ");
                    out.push_str(error.trim_end());
                }
            }
            for warning in warnings {
                out.push_str("\n    ");
                out.push_str(warning.trim_end());
            }
        }
        out
    }
}

/// The result of a row in a few words (CompileSuccess, CompileFailure,
/// the Skipping… strings), or where it stands.
pub fn outcome_label(outcome: Option<&Outcome>, target: CompileTarget) -> String {
    match outcome {
        None => aurora_i18n::tr!("script-queue-compile-waiting").into(),
        Some(Outcome::Compiled { .. }) => aurora_i18n::tr!("script-queue-compiled").into(),
        Some(Outcome::Failed { .. }) => aurora_i18n::tr!("script-queue-compile-failed").into(),
        Some(Outcome::Skipped(Skip::Permissions)) => aurora_i18n::tr!("script-queue-skip-permissions").into(),
        Some(Outcome::Skipped(Skip::Language)) => {
            aurora_i18n::tr!("script-queue-skip-language", target = target.name().to_string())
        }
        Some(Outcome::Skipped(Skip::Experience(name))) => {
            aurora_i18n::tr!("script-queue-skip-experience", experience = name.clone())
        }
        Some(Outcome::Error(reason)) => reason.clone(),
    }
}

/// What the app is to send for the queue.
#[derive(Debug, Clone, PartialEq)]
pub enum Need {
    /// GetScriptRunning; the answer lands in `build.contents.running`.
    AskRunning(ScriptTarget),
    Experiences {
        request: Uuid,
        target: ScriptTarget,
    },
    Load {
        request: Uuid,
        target: ScriptTarget,
    },
    /// An `#include` of the preprocessor: the app finds the inventory
    /// script of that name, tells [`Recompile::include_asset`] its asset
    /// and loads it under `request`, or answers [`Recompile::loaded`] with
    /// why it cannot.
    Include {
        request: Uuid,
        name: String,
    },
    Save {
        request: Uuid,
        target: ScriptTarget,
        options: ScriptOptions,
        source: String,
    },
}

enum Stage {
    Running,
    Experiences(Uuid),
    Loading(Uuid),
    Processing(Job),
    Saving(Uuid),
}

struct Current {
    row: usize,
    stage: Stage,
    since: Instant,
    running: bool,
    experience: Uuid,
}

struct PendingInclude {
    asset: Uuid,
    reply: mpsc::Sender<Result<Include, String>>,
}

/// The scripts of a recompile and the one being worked on.
pub struct Recompile {
    pub target: CompileTarget,
    pub rows: Vec<Row>,
    settings: ScriptSettings,
    environment: Environment,
    current: Option<Current>,
    out: Vec<Need>,
    includes: HashMap<Uuid, PendingInclude>,
    /// The preprocessor's warnings of a row, until its save's answer.
    warnings: HashMap<usize, Vec<String>>,
}

impl Recompile {
    pub fn new(target: CompileTarget, settings: ScriptSettings, agent: Uuid, agent_name: String) -> Recompile {
        Recompile {
            target,
            rows: Vec::new(),
            settings,
            environment: Environment { agent, agent_name },
            current: None,
            out: Vec::new(),
            includes: HashMap::new(),
            warnings: HashMap::new(),
        }
    }

    /// The scripts of one more object, in the order of its contents.
    pub fn add(&mut self, scripts: impl IntoIterator<Item = Candidate>) {
        self.rows.extend(scripts.into_iter().map(|c| Row {
            target: c.target,
            object: c.object,
            script: c.name,
            preprocessed: false,
            outcome: None,
            flags: c.flags,
            can_edit: c.can_edit,
            experiences: c.experiences,
        }));
    }

    /// Every script has a result.
    pub fn finished(&self) -> bool {
        self.current.is_none() && self.rows.iter().all(|r| r.outcome.is_some())
    }

    /// Where the script of `row` stands.
    pub fn step_of(&self, row: usize) -> Step {
        match &self.current {
            Some(c) if c.row == row => match c.stage {
                Stage::Running | Stage::Experiences(_) => Step::Checking,
                Stage::Loading(_) => Step::Loading,
                Stage::Processing(_) => Step::Preprocessing,
                Stage::Saving(_) => Step::Compiling,
            },
            _ => Step::Waiting,
        }
    }

    /// One of the queue's own requests (a load, an include, experiences or a
    /// save), whose answer comes back here and not to the editors.
    pub fn owns(&self, request: Uuid) -> bool {
        self.includes.contains_key(&request)
            || self.current.as_ref().is_some_and(|c| match c.stage {
                Stage::Experiences(r) | Stage::Loading(r) | Stage::Saving(r) => r == request,
                Stage::Running | Stage::Processing(_) => false,
            })
    }

    /// The failed scripts go through again (the sources fixed since).
    pub fn retry_failed(&mut self) {
        for row in &mut self.rows {
            if row.outcome.as_ref().is_some_and(Outcome::retryable) {
                row.outcome = None;
                row.preprocessed = false;
            }
        }
    }

    /// One frame: the next script is started, the current one moves on when
    /// its answer is there, and what to send is returned. `running` reads a
    /// script's running state from the replies (None until it came).
    pub fn poll(&mut self, now: Instant, running: impl Fn(ScriptTarget) -> Option<bool>) -> Vec<Need> {
        loop {
            let Some(current) = self.current.as_mut() else {
                let Some(row) = self.rows.iter().position(|r| r.outcome.is_none()) else {
                    break;
                };
                self.start(row, now);
                // a started script waits a frame for its running state: the
                // app forgets the older one only when it sends the ask
                if self.current.is_some() {
                    break;
                }
                continue;
            };
            let target = self.rows[current.row].target;
            if now.duration_since(current.since) > STEP_TIMEOUT {
                self.finish(Outcome::Error(aurora_i18n::tr!("script-queue-compile-timeout").into()));
                continue;
            }
            match &current.stage {
                Stage::Running => {
                    let Some(is_running) = running(target) else { break };
                    current.running = is_running;
                    current.since = now;
                    if self.rows[current.row].experiences {
                        let request = Uuid::new_v4();
                        current.stage = Stage::Experiences(request);
                        self.out.push(Need::Experiences { request, target });
                    } else {
                        let request = Uuid::new_v4();
                        current.stage = Stage::Loading(request);
                        self.out.push(Need::Load { request, target });
                    }
                    break;
                }
                Stage::Processing(job) => {
                    for include in job.includes.try_iter() {
                        self.includes.insert(
                            include.id,
                            PendingInclude {
                                asset: Uuid::nil(),
                                reply: include.reply,
                            },
                        );
                        self.out.push(Need::Include {
                            request: include.id,
                            name: include.name,
                        });
                    }
                    match job.done.try_recv() {
                        Ok(Ok(output)) => {
                            let request = Uuid::new_v4();
                            let options = ScriptOptions {
                                compile: self.target,
                                running: current.running,
                                experience: current.experience,
                            };
                            current.stage = Stage::Saving(request);
                            current.since = now;
                            self.includes.clear();
                            self.out.push(Need::Save {
                                request,
                                target,
                                options,
                                source: output.uploaded,
                            });
                            // the preprocessor's warnings wait with the row
                            // for the save's answer
                            self.warnings.insert(current.row, output.warnings);
                        }
                        Ok(Err(reason)) => {
                            self.includes.clear();
                            self.finish(Outcome::Error(reason));
                            continue;
                        }
                        Err(mpsc::TryRecvError::Empty) => {}
                        Err(mpsc::TryRecvError::Disconnected) => {
                            self.includes.clear();
                            self.finish(Outcome::Error(aurora_i18n::tr!("script-preproc-cancelled").into()));
                            continue;
                        }
                    }
                    break;
                }
                Stage::Experiences(_) | Stage::Loading(_) | Stage::Saving(_) => break,
            }
        }
        std::mem::take(&mut self.out)
    }

    fn start(&mut self, row: usize, now: Instant) {
        let r = &self.rows[row];
        if !r.can_edit {
            self.rows[row].outcome = Some(Outcome::Skipped(Skip::Permissions));
            return;
        }
        if !compatible(self.target, r.flags) {
            self.rows[row].outcome = Some(Outcome::Skipped(Skip::Language));
            return;
        }
        self.out.push(Need::AskRunning(r.target));
        self.current = Some(Current {
            row,
            stage: Stage::Running,
            since: now,
            running: false,
            experience: Uuid::nil(),
        });
    }

    fn finish(&mut self, outcome: Outcome) {
        if let Some(current) = self.current.take() {
            self.warnings.remove(&current.row);
            self.rows[current.row].outcome = Some(outcome);
        }
    }

    /// The script being worked on cannot go on (its rights changed, the
    /// object is gone, a locked attachment): it ends with `reason`.
    pub fn abandon(&mut self, reason: String) {
        self.includes.clear();
        self.finish(Outcome::Error(reason));
    }

    /// The script's associated experience and the ones the agent may use.
    pub fn experiences(&mut self, request: Uuid, result: ScriptExperiences, now: Instant) -> bool {
        let Some(current) = self.current.as_mut() else { return false };
        if !matches!(current.stage, Stage::Experiences(r) if r == request) {
            return false;
        }
        let target = self.rows[current.row].target;
        match allowed_experience(&result) {
            Ok(experience) => {
                current.experience = experience;
                let load = Uuid::new_v4();
                current.stage = Stage::Loading(load);
                current.since = now;
                self.out.push(Need::Load { request: load, target });
            }
            Err(outcome) => self.finish(outcome),
        }
        true
    }

    /// The asset an include's `__ASSETID__` gives (nil but for a full
    /// permission script), told before its load.
    pub fn include_asset(&mut self, request: Uuid, asset: Uuid) {
        if let Some(include) = self.includes.get_mut(&request) {
            include.asset = asset;
        }
    }

    /// A script's text, or an include's: false when the request is not
    /// the queue's.
    pub fn loaded(&mut self, request: Uuid, result: Result<String, String>, now: Instant) -> bool {
        if let Some(include) = self.includes.remove(&request) {
            let _ = include.reply.send(result.map(|source| Include {
                source,
                asset: include.asset,
            }));
            return true;
        }
        let Some(current) = self.current.as_mut() else { return false };
        if !matches!(current.stage, Stage::Loading(r) if r == request) {
            return false;
        }
        let source = match result {
            Ok(source) => source,
            Err(reason) => {
                self.finish(Outcome::Error(reason));
                return true;
            }
        };
        let row = &mut self.rows[current.row];
        current.since = now;
        if preprocesses(&self.settings, self.target, row.flags) {
            row.preprocessed = true;
            current.stage = Stage::Processing(preprocessor::start(
                preprocessor::decode(&source),
                row.script.clone(),
                self.settings.clone(),
                self.environment.clone(),
            ));
        } else {
            // LLQueuedScriptAssetUpload: the text as it is
            let request = Uuid::new_v4();
            current.stage = Stage::Saving(request);
            self.out.push(Need::Save {
                request,
                target: row.target,
                options: ScriptOptions {
                    compile: self.target,
                    running: current.running,
                    experience: current.experience,
                },
                source,
            });
        }
        true
    }

    /// The save's answer: compiled, or the compiler's errors.
    pub fn saved(&mut self, request: Uuid, result: &Result<ScriptSaved, String>) -> bool {
        let Some(current) = self.current.as_ref() else { return false };
        if !matches!(current.stage, Stage::Saving(r) if r == request) {
            return false;
        }
        let warnings = self.warnings.remove(&current.row).unwrap_or_default();
        let outcome = match result {
            Ok(saved) if saved.compiled => Outcome::Compiled { warnings },
            Ok(saved) => Outcome::Failed {
                errors: saved.errors.iter().map(|e| e.replace('\n', "")).collect(),
                warnings,
            },
            Err(reason) => Outcome::Error(reason.clone()),
        };
        self.finish(outcome);
        true
    }

    /// The whole queue as text, for the clipboard.
    pub fn report(&self) -> String {
        let mut out = String::new();
        for row in &self.rows {
            out.push_str(&row.text(self.target));
            out.push('\n');
        }
        out
    }
}

/// SkippingIncompatibleScript: SLua source compiles only to `luau`, LSL
/// source to the three others (the item's subtype names the language).
pub fn compatible(target: CompileTarget, flags: u32) -> bool {
    (target == CompileTarget::Luau) == is_slua_item(flags)
}

/// Firestorm preprocesses in the queue when its preprocessor is on; SLua
/// is never preprocessed (LLPreviewLSL::saveIfNeeded).
fn preprocesses(settings: &ScriptSettings, target: CompileTarget, flags: u32) -> bool {
    settings.preprocessor && target != CompileTarget::Luau && !is_slua_item(flags)
}

/// The experience to save the script with, or why it is not recompiled
/// (CompileNoExperiencePerm, or an experience that could not be read).
fn allowed_experience(result: &ScriptExperiences) -> Result<Uuid, Outcome> {
    let associated = result.associated.clone().map_err(Outcome::Error)?;
    if associated.is_nil() {
        return Ok(associated);
    }
    let usable = result
        .available
        .as_ref()
        .is_ok_and(|list| list.iter().any(|e| e.id == associated && e.selectable));
    if usable {
        return Ok(associated);
    }
    let name = result
        .available
        .as_ref()
        .ok()
        .and_then(|list| list.iter().find(|e| e.id == associated))
        .map_or_else(|| associated.to_string(), |e| e.name.clone());
    Err(Outcome::Skipped(Skip::Experience(name)))
}

/// The script a row names, in a fresh listing of its object's contents:
/// the same item when it is still there, else the one script of the same
/// name (an item the simulator listed under another id since). None when
/// it is gone, or when several scripts share the name and none is the
/// item: which one was compiled cannot be told.
pub fn find_again<'a>(item: Uuid, name: &str, scripts: impl IntoIterator<Item = (Uuid, &'a str)>) -> Option<Uuid> {
    let mut named = None;
    let mut several = false;
    for (id, script) in scripts {
        if id == item {
            return Some(id);
        }
        if script == name {
            several |= named.is_some();
            named = Some(id);
        }
    }
    named.filter(|_| !several)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_is_found_again_by_its_item_then_by_its_one_name() {
        let (a, b, c) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        // still listed: that item, even beside another of its name
        assert_eq!(find_again(a, "Door", [(b, "Door"), (a, "Door")]), Some(a));
        // listed again under another id: the one script of its name
        assert_eq!(find_again(a, "Door", [(c, "Lamp"), (b, "Door")]), Some(b));
        // two of that name and neither the item: no guess
        assert_eq!(find_again(a, "Door", [(b, "Door"), (c, "Door")]), None);
        // gone
        assert_eq!(find_again(a, "Door", [(c, "Lamp")]), None);
    }
    use aurora_net::scripts::experiences::ScriptExperience;

    const SLUA: u32 = 1;

    fn script(n: u128, flags: u32, can_edit: bool, experiences: bool) -> Candidate {
        Candidate {
            target: ScriptTarget {
                object: Uuid::from_u128(100),
                item: Uuid::from_u128(n),
            },
            object: "Door".into(),
            name: format!("Script {n}"),
            flags,
            can_edit,
            experiences,
        }
    }

    fn queue(target: CompileTarget, preprocessor: bool) -> Recompile {
        let settings = ScriptSettings {
            preprocessor,
            ..ScriptSettings::default()
        };
        Recompile::new(target, settings, Uuid::from_u128(7), "Pip".into())
    }

    fn saved(compiled: bool, errors: &[&str]) -> Result<ScriptSaved, String> {
        Ok(ScriptSaved {
            asset: Uuid::from_u128(9),
            compiled,
            checked: true,
            errors: errors.iter().map(|e| (*e).to_owned()).collect(),
        })
    }

    /// Polls with every script stopped until a need comes, the
    /// preprocessor's thread included.
    fn next(q: &mut Recompile, now: Instant) -> Vec<Need> {
        for _ in 0..500 {
            let needs = q.poll(now, |_| Some(false));
            if !needs.is_empty() || q.finished() {
                return needs;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("no need came");
    }

    #[test]
    fn scripts_without_rights_or_of_the_other_language_are_skipped_without_a_request() {
        let mut q = queue(CompileTarget::Mono, false);
        q.add([script(1, 0, false, false), script(2, SLUA, true, false)]);
        assert!(q.poll(Instant::now(), |_| None).is_empty());
        assert!(q.finished());
        assert_eq!(q.rows[0].outcome, Some(Outcome::Skipped(Skip::Permissions)));
        assert_eq!(q.rows[1].outcome, Some(Outcome::Skipped(Skip::Language)));
        // SLua source compiles only to luau, LSL to the three others
        assert!(compatible(CompileTarget::Luau, SLUA) && !compatible(CompileTarget::Luau, 0));
        assert!(compatible(CompileTarget::LslLuau, 0) && !compatible(CompileTarget::LslLuau, SLUA));
    }

    #[test]
    fn a_script_is_saved_again_as_it_is_and_keeps_its_running_state() {
        let now = Instant::now();
        let mut q = queue(CompileTarget::Lsl2, false);
        q.add([script(1, 0, true, false)]);
        let target = q.rows[0].target;
        assert_eq!(q.poll(now, |_| None), vec![Need::AskRunning(target)]);
        // nothing more until the running state is known
        assert!(q.poll(now, |_| None).is_empty());
        assert_eq!(q.step_of(0), Step::Checking);
        let [Need::Load { request, .. }] = q.poll(now, |_| Some(false))[..] else {
            panic!()
        };
        assert!(q.owns(request));
        assert!(q.loaded(request, Ok("default {}".into()), now));
        let needs = q.poll(now, |_| Some(false));
        let [
            Need::Save {
                request,
                options,
                ref source,
                ..
            },
        ] = needs[..]
        else {
            panic!()
        };
        assert_eq!(source, "default {}");
        assert_eq!(options.compile, CompileTarget::Lsl2);
        assert!(!options.running, "a stopped script stays stopped");
        assert!(options.experience.is_nil());
        assert_eq!(q.step_of(0), Step::Compiling);
        assert!(q.saved(request, &saved(true, &[])));
        assert!(q.finished());
        assert_eq!(q.rows[0].outcome, Some(Outcome::Compiled { warnings: vec![] }));
        assert!(!q.owns(request) && !q.saved(request, &saved(true, &[])));
    }

    #[test]
    fn a_failure_keeps_its_errors_for_the_clipboard_and_can_run_again() {
        let now = Instant::now();
        let mut q = queue(CompileTarget::Mono, false);
        q.add([script(1, 0, true, false), script(2, 0, true, false)]);
        for compiled in [false, true] {
            next(&mut q, now);
            let [Need::Load { request, .. }] = next(&mut q, now)[..] else {
                panic!()
            };
            q.loaded(request, Ok("x".into()), now);
            let [Need::Save { request, .. }] = next(&mut q, now)[..] else {
                panic!()
            };
            q.saved(request, &saved(compiled, &["(3, 4) : ERROR : Syntax error\n"]));
        }
        assert!(q.finished());
        let failed = Outcome::Failed {
            errors: vec!["(3, 4) : ERROR : Syntax error".into()],
            warnings: vec![],
        };
        assert_eq!(q.rows[0].outcome, Some(failed));
        let report = q.report();
        assert!(report.contains("Door › Script 1: "));
        assert!(report.contains("\n    (3, 4) : ERROR : Syntax error\n"));
        // only the failure goes through again
        q.retry_failed();
        assert!(q.rows[0].outcome.is_none() && q.rows[1].outcome.is_some());
        assert_eq!(next(&mut q, now), vec![Need::AskRunning(q.rows[0].target)]);
    }

    #[test]
    fn an_experience_the_agent_may_not_compile_for_skips_the_script() {
        let now = Instant::now();
        let exp = Uuid::from_u128(55);
        let with = |selectable: bool| ScriptExperiences {
            associated: Ok(exp),
            available: Ok(vec![ScriptExperience {
                id: exp,
                name: "Quest".into(),
                selectable,
            }]),
        };
        for (result, skipped) in [
            (with(false), Some(Outcome::Skipped(Skip::Experience("Quest".into())))),
            (
                ScriptExperiences {
                    associated: Err("no metadata".into()),
                    available: Ok(vec![]),
                },
                Some(Outcome::Error("no metadata".into())),
            ),
            (with(true), None),
        ] {
            let mut q = queue(CompileTarget::Mono, false);
            q.add([script(1, 0, true, true)]);
            next(&mut q, now);
            let [Need::Experiences { request, .. }] = next(&mut q, now)[..] else {
                panic!()
            };
            assert!(q.experiences(request, result, now));
            if skipped.is_some() {
                assert_eq!(q.rows[0].outcome, skipped);
                continue;
            }
            let [Need::Load { request, .. }] = next(&mut q, now)[..] else {
                panic!()
            };
            q.loaded(request, Ok("x".into()), now);
            let [Need::Save { options, .. }] = next(&mut q, now)[..] else {
                panic!()
            };
            assert_eq!(options.experience, exp, "the script keeps its experience");
        }
    }

    #[test]
    fn with_the_preprocessor_includes_are_read_again_from_the_original_source() {
        let now = Instant::now();
        let mut q = queue(CompileTarget::Mono, true);
        q.add([script(1, 0, true, false)]);
        next(&mut q, now);
        let [Need::Load { request, .. }] = next(&mut q, now)[..] else {
            panic!()
        };
        q.loaded(
            request,
            Ok("#include \"lib.lsl\"\ndefault { state_entry() { greet(); } }\n".into()),
            now,
        );
        assert!(q.rows[0].preprocessed);
        let [Need::Include { request, ref name }] = next(&mut q, now)[..] else {
            panic!()
        };
        assert_eq!(name, "lib.lsl");
        assert!(q.owns(request));
        q.include_asset(request, Uuid::nil());
        assert!(q.loaded(request, Ok("greet() { llOwnerSay(\"fresh\"); }\n".into()), now));
        let needs = next(&mut q, now);
        let [Need::Save { ref source, .. }] = needs[..] else {
            panic!("{needs:?}")
        };
        assert!(source.contains("llOwnerSay(\"fresh\")"), "the include as it is now");
        assert!(source.contains("//start_unprocessed_text"), "the original kept for next time");
    }

    #[test]
    fn a_step_without_an_answer_times_out() {
        let now = Instant::now();
        let mut q = queue(CompileTarget::Mono, false);
        q.add([script(1, 0, true, false)]);
        q.poll(now, |_| None);
        q.poll(now + STEP_TIMEOUT + Duration::from_secs(1), |_| None);
        assert!(matches!(q.rows[0].outcome, Some(Outcome::Error(_))));
        assert!(q.finished());
    }
}
