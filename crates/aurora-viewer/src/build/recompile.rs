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
//!   `ui::script_queue`), where Firestorm only appends lines to a list;
//! - one recompile holds every object recompiled since its window opened,
//!   as a tree (`Object`), where Firestorm opens a floater per action: an
//!   object is added, recompiled again (all of it, or its failures) for a
//!   target of its own, or taken out, while the others go on. Every run of
//!   an object lists its contents afresh, as a save gives a script another
//!   item id.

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
/// How long a script waits for its running state before its object is
/// listed again and the state asked anew.
pub const RUNNING_WAIT: Duration = Duration::from_secs(4);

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
    /// Saved, but the region's answer does not say that it compiled
    /// (`ScriptSaved::checked`).
    Saved {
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
    /// Stays the row's while rows of other objects come and go (the
    /// window's buttons and a script waiting to open name it).
    pub id: u64,
    /// What it is compiled for: its object's target.
    pub compile: CompileTarget,
    pub target: ScriptTarget,
    pub object: String,
    pub script: String,
    /// Its text went through the preprocessor: compile errors count the
    /// lines of the uploaded (processed) text.
    pub preprocessed: bool,
    /// The text it uploaded, kept while the row's result stands: when the
    /// script is opened from the row, its errors are shown only if the
    /// editor still holds that text, and are read in it when it differs
    /// from the source the editor shows (processed by this run or by an
    /// earlier save).
    pub uploaded: Option<String>,
    pub outcome: Option<Outcome>,
    flags: u32,
    can_edit: bool,
    experiences: bool,
}

impl Row {
    /// The item's flags: their low byte is the script's language.
    pub fn flags(&self) -> u32 {
        self.flags
    }

    /// The row as plain text, for the clipboard: the script, then its
    /// result, then each error or warning on a line of its own.
    pub fn text(&self) -> String {
        let mut out = format!(
            "{} › {}: {}",
            self.object,
            self.script,
            outcome_label(self.outcome.as_ref(), self.compile)
        );
        if let Some(Outcome::Compiled { warnings } | Outcome::Saved { warnings } | Outcome::Failed { warnings, .. }) = &self.outcome {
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
        Some(Outcome::Saved { .. }) => aurora_i18n::tr!("script-queue-saved-unconfirmed").into(),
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
    /// The object's contents listed again (RequestTaskInventory): its
    /// rows follow their scripts to the item ids the listing gives.
    Relist(Uuid),
    /// The object's last script has its result after one of its scripts
    /// was saved earlier: its contents are listed once, for the item ids
    /// the saves gave (the save's own answer lists them when it is the
    /// last one, `App::recompile_saved`).
    ListSaved(Uuid),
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

/// Which text of a script was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Revision {
    /// Its asset as listed: nil when the listing leaves it out.
    pub asset: Uuid,
    /// The editor saves of it answered by then
    /// (`contents::Contents::editor_saves`): tells a save apart where the
    /// asset does not.
    pub saves: u64,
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
    /// When its running state was last asked.
    asked: Instant,
    running: bool,
    experience: Uuid,
    /// The revision its experience and its text were read from
    /// ([`Recompile::reading`]).
    read: Option<Revision>,
}

/// A save sent for a script of an object taken out since.
struct LetGo {
    object: Uuid,
    /// The object's name and the script's, for the log.
    name: String,
    script: String,
    since: Instant,
    compile: CompileTarget,
    read: Option<Revision>,
}

struct PendingInclude {
    asset: Uuid,
    reply: mpsc::Sender<Result<Include, String>>,
}

/// What an object's next listing does to its rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Redo {
    /// Its scripts as listed now, every one of them compiled.
    All,
    /// Only the scripts that failed, found again in the listing.
    Failed,
}

/// Where an object's listing stands.
#[derive(Debug, Clone)]
pub enum Listing {
    /// Its contents are asked for.
    Asked(Redo),
    /// Listed, waiting for its turn at the next poll.
    Ready(Redo, Vec<Candidate>),
    /// Listed while one of its scripts was under way, whose save may give
    /// that script another item id after the listing: listed once more
    /// when it ends.
    Stale(Redo),
    Listed,
    /// Its contents did not come in time, or it is gone.
    Missed,
}

/// An object of the recompile: a node of the window's tree.
#[derive(Debug, Clone)]
pub struct Object {
    pub id: Uuid,
    pub name: String,
    /// The target of its last run (the window's own, or the one picked in
    /// the right-click menu or in the object's own menu).
    pub compile: CompileTarget,
    pub listing: Listing,
    /// The linkset it is a child prim of: the root's id and name. None for
    /// a root (or a prim alone). The window hangs a linkset's prims under
    /// one node; each prim keeps its own listing and saves.
    pub linkset: Option<(Uuid, String)>,
}

impl Object {
    /// The id of the linkset node the prim hangs under.
    pub fn linkset_id(&self) -> Uuid {
        self.linkset.as_ref().map_or(self.id, |(root, _)| *root)
    }
}

/// The scripts of a recompile and the one being worked on.
pub struct Recompile {
    /// This recompile's own id: what its window keeps per object (folded,
    /// failures seen, a menu open) starts afresh with the next one.
    pub run: Uuid,
    /// The window's target: Recompile at its foot runs every object for it.
    pub target: CompileTarget,
    pub rows: Vec<Row>,
    /// The objects, in the order they came.
    pub objects: Vec<Object>,
    /// Objects to list again (`Listing::Stale`), taken by the app.
    pub relist: Vec<(Uuid, String)>,
    /// Saves sent for scripts of objects taken out since, until their
    /// answer.
    let_go: HashMap<Uuid, LetGo>,
    next_id: u64,
    settings: ScriptSettings,
    environment: Environment,
    current: Option<Current>,
    out: Vec<Need>,
    includes: HashMap<Uuid, PendingInclude>,
    /// The preprocessor's warnings of a row, until its save's answer.
    warnings: HashMap<usize, Vec<String>>,
    /// Objects with a script saved while others of theirs still waited:
    /// listed once when the last one has its result, whatever ends it (a
    /// skip, an error, a removal), not only another save.
    saved_unlisted: Vec<Uuid>,
}

impl Recompile {
    pub fn new(target: CompileTarget, settings: ScriptSettings, agent: Uuid, agent_name: String) -> Recompile {
        Recompile {
            run: Uuid::new_v4(),
            target,
            rows: Vec::new(),
            objects: Vec::new(),
            relist: Vec::new(),
            let_go: HashMap::new(),
            next_id: 0,
            settings,
            environment: Environment { agent, agent_name },
            current: None,
            out: Vec::new(),
            includes: HashMap::new(),
            saved_unlisted: Vec::new(),
            warnings: HashMap::new(),
        }
    }

    /// Scripts for `compile`, in the order of their object's contents.
    fn add(&mut self, compile: CompileTarget, scripts: impl IntoIterator<Item = Candidate>) {
        for c in scripts {
            self.next_id += 1;
            self.rows.push(Row {
                id: self.next_id,
                compile,
                target: c.target,
                object: c.object,
                script: c.name,
                preprocessed: false,
                uploaded: None,
                outcome: None,
                flags: c.flags,
                can_edit: c.can_edit,
                experiences: c.experiences,
            });
        }
    }

    /// An object is (again) to be recompiled for `compile`: it waits for
    /// its contents, listed afresh ([`Recompile::listed`]). A new object
    /// goes at the end of the tree; one already there keeps its place.
    pub fn queue_object(&mut self, id: Uuid, name: String, compile: CompileTarget, redo: Redo) {
        match self.objects.iter_mut().find(|o| o.id == id) {
            Some(o) => {
                o.name = name;
                o.compile = compile;
                o.listing = Listing::Asked(redo);
            }
            None => self.objects.push(Object {
                id,
                name,
                compile,
                listing: Listing::Asked(redo),
                linkset: None,
            }),
        }
    }

    /// The prim `id` is a child of the linkset whose root is `root`, named
    /// `name`; nothing for the root itself.
    pub fn set_linkset(&mut self, id: Uuid, root: Uuid, name: String) {
        if let Some(o) = self.objects.iter_mut().find(|o| o.id == id) {
            o.linkset = (root != id).then_some((root, name));
        }
    }

    /// An object's contents as listed now: its rows follow at the next
    /// poll. Listed while one of its scripts is under way, it is listed
    /// once more when that script ends.
    pub fn listed(&mut self, id: Uuid, scripts: Vec<Candidate>) {
        let busy = self.busy(id);
        if let Some(o) = self.objects.iter_mut().find(|o| o.id == id)
            && let Listing::Asked(redo) = o.listing
        {
            o.listing = if busy {
                Listing::Stale(redo)
            } else {
                Listing::Ready(redo, scripts)
            };
        }
    }

    /// An object's contents did not come (or it is gone): its results stay
    /// as they were. Its scripts not started yet do not run from the older
    /// listing, for the target it had: they end with an error, to be found
    /// again by the next run.
    pub fn missed(&mut self, id: Uuid) {
        let Some(o) = self.objects.iter_mut().find(|o| o.id == id) else {
            return;
        };
        if !matches!(o.listing, Listing::Asked(_)) {
            return;
        }
        o.listing = Listing::Missed;
        let under_way = self.current.as_ref().map(|c| c.row);
        for (n, row) in self.rows.iter_mut().enumerate() {
            if row.target.object == id && row.outcome.is_none() && under_way != Some(n) {
                row.outcome = Some(Outcome::Error(aurora_i18n::tr!("script-queue-object-missed").into()));
            }
        }
    }

    /// The script settings as they are now, for the scripts to come: an
    /// option turned off (the includes read from disk) is off for a window
    /// already open too. The one being preprocessed goes on with its own.
    pub fn set_settings(&mut self, settings: &ScriptSettings) {
        if self.settings != *settings {
            self.settings.clone_from(settings);
        }
    }

    /// What the save sent as `request` compiles its script for.
    pub fn compiles_for(&self, request: Uuid) -> Option<CompileTarget> {
        if let Some(let_go) = self.let_go.get(&request) {
            return Some(let_go.compile);
        }
        let current = self.current.as_ref()?;
        matches!(current.stage, Stage::Saving(r) if r == request).then(|| self.rows[current.row].compile)
    }

    /// The experience or the text asked for as `request` is that of `now`.
    /// False when the script was saved (or replaced) between the two: the
    /// experience read is that of the older one, so it is to start over
    /// ([`Recompile::start_over`]) and not to be loaded.
    #[must_use]
    pub fn reading(&mut self, request: Uuid, now: Revision) -> bool {
        if let Some(c) = self.current.as_mut()
            && matches!(c.stage, Stage::Experiences(r) | Stage::Loading(r) if r == request)
        {
            return *c.read.get_or_insert(now) == now;
        }
        true
    }

    /// The script saved as `request` was saved again since, by its editor:
    /// such a save was answered, or the asset it has now is neither the one
    /// the save was made from nor the one it gave (`saved`).
    pub fn superseded(&self, request: Uuid, now: Revision, saved: Uuid) -> bool {
        let read = match self.let_go.get(&request) {
            Some(let_go) => let_go.read,
            None => self
                .current
                .as_ref()
                .filter(|c| matches!(c.stage, Stage::Saving(r) if r == request))
                .and_then(|c| c.read),
        };
        read.is_some_and(|read| read.saves != now.saves || (now.asset != saved && read.asset != now.asset))
    }

    /// The script about to be saved as `request` was read from another
    /// revision than `now`, the one it has now: it was saved, or replaced
    /// by another of its name, since.
    pub fn outdated(&self, request: Uuid, now: Revision) -> bool {
        self.current
            .as_ref()
            .is_some_and(|c| matches!(c.stage, Stage::Saving(r) if r == request) && c.read.is_some_and(|read| read != now))
    }

    /// The script being worked on starts over, nothing having been sent for
    /// it: the app asks its running state again, then it is read anew.
    pub fn start_over(&mut self, now: Instant) {
        self.includes.clear();
        if let Some(c) = self.current.as_mut() {
            self.warnings.remove(&c.row);
            let row = &mut self.rows[c.row];
            row.preprocessed = false;
            row.uploaded = None;
            c.stage = Stage::Running;
            c.since = now;
            c.asked = now;
            c.read = None;
            c.experience = Uuid::nil();
        }
    }

    /// An object taken out of the tree with its rows. A script of it under
    /// way is let go: a save already sent is done all the same, and its
    /// answer is no longer the queue's.
    pub fn remove_object(&mut self, id: Uuid) {
        let object = self
            .objects
            .iter()
            .find(|o| o.id == id)
            .map_or_else(|| id.to_string(), |o| o.name.clone());
        let untouched = self.object_rows(id).filter(|(_, r)| r.outcome.is_none()).count();
        match self.current.as_ref().filter(|c| self.rows[c.row].target.object == id) {
            Some(c) => {
                let script = self.rows[c.row].script.clone();
                if let Stage::Saving(request) = c.stage {
                    log::info!(
                        "recompile: \"{object}\" taken out while \"{script}\" was compiling: its save was sent, its answer is logged when it comes; {} other script(s) not started",
                        untouched - 1
                    );
                    self.let_go.insert(
                        request,
                        LetGo {
                            object: id,
                            name: object,
                            script,
                            since: Instant::now(),
                            compile: self.rows[c.row].compile,
                            read: c.read,
                        },
                    );
                } else {
                    log::info!(
                        "recompile: \"{object}\" taken out while \"{script}\" was at {:?}: nothing was sent for it, it is unchanged; {} other script(s) not started",
                        self.step_of(c.row),
                        untouched - 1
                    );
                }
            }
            None => log::info!("recompile: \"{object}\" taken out; {untouched} script(s) not started"),
        }
        self.drop_rows(id);
        self.objects.retain(|o| o.id != id);
        // nor listed once more
        self.relist.retain(|(o, _)| *o != id);
    }

    /// A save let go whose answer has not come within `STEP_TIMEOUT` (a
    /// teleport, the region gone) is given up, logged; true while some
    /// are still awaited.
    pub fn expire_let_go(&mut self, now: Instant) -> bool {
        self.let_go.retain(|_, let_go| {
            let keep = now.saturating_duration_since(let_go.since) <= STEP_TIMEOUT;
            if !keep {
                let LetGo { name, script, .. } = let_go;
                log::warn!(
                    "recompile: \"{script}\" of \"{name}\", taken out while compiling: no answer to its save within {} s",
                    STEP_TIMEOUT.as_secs()
                );
            }
            keep
        });
        self.waiting()
    }

    /// Every script of the object has its result (or the object is gone
    /// from the tree): its contents can be listed once, for the item ids
    /// its saves gave.
    pub fn object_finished(&self, id: Uuid) -> bool {
        self.object_rows(id).all(|(_, r)| r.outcome.is_some())
    }

    /// The object's contents are still to be read: it waits for its listing
    /// (it has no row before the first), or has scripts without a result.
    pub fn needs_contents(&self, id: Uuid) -> bool {
        !self.object_finished(id)
            || self
                .objects
                .iter()
                .any(|o| o.id == id && !matches!(o.listing, Listing::Listed | Listing::Missed))
    }

    /// The one row of that object with that script's name, once its rows
    /// were made again (a run lists the contents afresh, rows and ids new).
    pub fn find_row(&self, object: Uuid, script: &str) -> Option<u64> {
        let mut rows = self.object_rows(object).filter(|(_, r)| r.script == script);
        match (rows.next(), rows.next()) {
            (Some((_, r)), None) => Some(r.id),
            _ => None,
        }
    }

    /// The window closes: every object is taken out as by its ✕. Whether a
    /// save already sent is still to be answered, so that whoever closes it
    /// keeps the queue until then.
    pub fn closing(&mut self) -> bool {
        for id in self.objects.iter().map(|o| o.id).collect::<Vec<_>>() {
            self.remove_object(id);
        }
        self.waiting()
    }

    /// The objects with saves answered whose contents were to be listed at
    /// their end (`saved_unlisted`), when the window closes before it.
    pub fn take_unlisted(&mut self) -> Vec<Uuid> {
        std::mem::take(&mut self.saved_unlisted)
    }

    /// A save sent for an object taken out has not been answered yet.
    pub fn waiting(&self) -> bool {
        !self.let_go.is_empty()
    }

    /// One of the object's scripts is under way.
    pub fn busy(&self, id: Uuid) -> bool {
        self.current.as_ref().is_some_and(|c| self.rows[c.row].target.object == id)
    }

    /// The rows of an object, with their places.
    pub fn object_rows(&self, id: Uuid) -> impl Iterator<Item = (usize, &Row)> {
        self.rows.iter().enumerate().filter(move |(_, r)| r.target.object == id)
    }

    /// The row of that id.
    pub fn row(&self, id: u64) -> Option<&Row> {
        self.rows.iter().find(|r| r.id == id)
    }

    pub fn row_mut(&mut self, id: u64) -> Option<&mut Row> {
        self.rows.iter_mut().find(|r| r.id == id)
    }

    /// The rows of an object go, the places of the others kept in step.
    fn drop_rows(&mut self, object: Uuid) {
        if self.busy(object) {
            self.current = None;
            self.includes.clear();
        }
        let mut kept = 0;
        let places: Vec<Option<usize>> = self
            .rows
            .iter()
            .map(|r| {
                (r.target.object != object).then(|| {
                    kept += 1;
                    kept - 1
                })
            })
            .collect();
        self.rows.retain(|r| r.target.object != object);
        if let Some(c) = self.current.as_mut() {
            c.row = places[c.row].expect("the current row is kept");
        }
        self.warnings = std::mem::take(&mut self.warnings)
            .into_iter()
            .filter_map(|(row, w)| places[row].map(|n| (n, w)))
            .collect();
    }

    /// The listing of an object takes effect: its rows as listed (`All`),
    /// or its failures found again and run once more (`Failed`; a script
    /// gone since says so).
    fn apply(&mut self, at: usize, redo: Redo, scripts: Vec<Candidate>) {
        let (id, compile) = (self.objects[at].id, self.objects[at].compile);
        match redo {
            Redo::All => {
                self.drop_rows(id);
                self.add(compile, scripts);
            }
            Redo::Failed => {
                for row in self.rows.iter_mut().filter(|r| r.target.object == id) {
                    if !row.outcome.as_ref().is_some_and(Outcome::retryable) {
                        continue;
                    }
                    let found = find_again(
                        row.target.item,
                        &row.script,
                        scripts.iter().map(|c| (c.target.item, c.name.as_str())),
                    );
                    let Some(c) = found.and_then(|item| scripts.iter().find(|c| c.target.item == item)) else {
                        row.outcome = Some(Outcome::Error(aurora_i18n::tr!("script-queue-script-gone").into()));
                        continue;
                    };
                    row.target = c.target;
                    row.flags = c.flags;
                    row.can_edit = c.can_edit;
                    row.experiences = c.experiences;
                    row.compile = compile;
                    row.preprocessed = false;
                    row.uploaded = None;
                    row.outcome = None;
                }
            }
        }
    }

    /// Every object is listed and every script has a result.
    pub fn finished(&self) -> bool {
        self.current.is_none()
            && self.rows.iter().all(|r| r.outcome.is_some())
            && self.objects.iter().all(|o| matches!(o.listing, Listing::Listed | Listing::Missed))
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
            || self.let_go.contains_key(&request)
            || self.current.as_ref().is_some_and(|c| match c.stage {
                Stage::Experiences(r) | Stage::Loading(r) | Stage::Saving(r) => r == request,
                Stage::Running | Stage::Processing(_) => false,
            })
    }

    /// One frame: the next script is started, the current one moves on when
    /// its answer is there, and what to send is returned. `running` reads a
    /// script's running state from the replies (None until it came).
    pub fn poll(&mut self, now: Instant, running: impl Fn(ScriptTarget) -> Option<bool>) -> Vec<Need> {
        for at in 0..self.objects.len() {
            if let Listing::Stale(redo) = self.objects[at].listing
                && !self.busy(self.objects[at].id)
            {
                self.objects[at].listing = Listing::Asked(redo);
                self.relist.push((self.objects[at].id, self.objects[at].name.clone()));
            }
            if matches!(self.objects[at].listing, Listing::Ready(..)) && !self.busy(self.objects[at].id) {
                let Listing::Ready(redo, scripts) = std::mem::replace(&mut self.objects[at].listing, Listing::Listed) else {
                    unreachable!()
                };
                self.apply(at, redo, scripts);
            }
        }
        loop {
            let Some(current) = self.current.as_mut() else {
                // an object being listed again waits: its rows are about
                // to be replaced or found again
                let listing = |object: Uuid| {
                    self.objects
                        .iter()
                        .any(|o| o.id == object && matches!(o.listing, Listing::Asked(_) | Listing::Ready(..) | Listing::Stale(_)))
                };
                let Some(row) = self.rows.iter().position(|r| r.outcome.is_none() && !listing(r.target.object)) else {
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
                    let Some(is_running) = running(target) else {
                        // no answer: the item may be listed under another id
                        // since a save (the simulator's listing can lag
                        // behind it, seen on the grid on 2026-12-03); the
                        // contents are listed again, the row follows its
                        // script, and it is asked by the id it has then
                        if now.saturating_duration_since(current.asked) >= RUNNING_WAIT {
                            current.asked = now;
                            self.out.push(Need::Relist(target.object));
                            self.out.push(Need::AskRunning(target));
                        }
                        break;
                    };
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
                                compile: self.rows[current.row].compile,
                                running: current.running,
                                experience: current.experience,
                            };
                            current.stage = Stage::Saving(request);
                            current.since = now;
                            self.rows[current.row].uploaded = Some(output.uploaded.clone());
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
        let (done, waiting): (Vec<Uuid>, Vec<Uuid>) = std::mem::take(&mut self.saved_unlisted)
            .into_iter()
            .partition(|&o| self.object_finished(o));
        self.saved_unlisted = waiting;
        self.out.extend(done.into_iter().map(Need::ListSaved));
        std::mem::take(&mut self.out)
    }

    fn start(&mut self, row: usize, now: Instant) {
        let r = &self.rows[row];
        if !r.can_edit {
            self.rows[row].outcome = Some(Outcome::Skipped(Skip::Permissions));
            return;
        }
        if !compatible(r.compile, r.flags) {
            self.rows[row].outcome = Some(Outcome::Skipped(Skip::Language));
            return;
        }
        self.out.push(Need::AskRunning(r.target));
        self.current = Some(Current {
            row,
            stage: Stage::Running,
            since: now,
            asked: now,
            running: false,
            experience: Uuid::nil(),
            read: None,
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
        if preprocesses(&self.settings, row.compile, row.flags) {
            row.preprocessed = true;
            current.stage = Stage::Processing(preprocessor::start(
                preprocessor::decode(&source),
                row.script.clone(),
                self.settings.clone(),
                self.environment.clone(),
            ));
        } else {
            // LLQueuedScriptAssetUpload: the text as it is (one processed by
            // an earlier save included: its errors count the lines of that
            // text, which the editor shows decoded)
            row.uploaded = Some(source.clone());
            let request = Uuid::new_v4();
            current.stage = Stage::Saving(request);
            self.out.push(Need::Save {
                request,
                target: row.target,
                options: ScriptOptions {
                    compile: row.compile,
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
        // a script of an object taken out while it compiled
        if let Some(LetGo { object, name, script, .. }) = self.let_go.remove(&request) {
            match result {
                Ok(saved) if saved.compiled => {
                    log::info!("recompile: \"{script}\" of \"{name}\", taken out while compiling: compiled")
                }
                Ok(saved) => log::warn!(
                    "recompile: \"{script}\" of \"{name}\", taken out while compiling: failed: {}",
                    saved.errors.iter().map(|e| e.trim_end()).collect::<Vec<_>>().join(" | ")
                ),
                Err(reason) => log::warn!("recompile: \"{script}\" of \"{name}\", taken out while compiling: not saved: {reason}"),
            }
            // the object is back in the tree with scripts still to go: the
            // listing this save is owed waits for the last of them
            if !self.object_finished(object) && !self.saved_unlisted.contains(&object) {
                self.saved_unlisted.push(object);
            }
            return true;
        }
        let Some(current) = self.current.as_ref() else { return false };
        if !matches!(current.stage, Stage::Saving(r) if r == request) {
            return false;
        }
        let warnings = self.warnings.remove(&current.row).unwrap_or_default();
        let outcome = match result {
            Ok(saved) if saved.compiled && saved.checked => Outcome::Compiled { warnings },
            Ok(saved) if saved.compiled => Outcome::Saved { warnings },
            Ok(saved) => Outcome::Failed {
                errors: saved.errors.iter().map(|e| e.replace('\n', "")).collect(),
                warnings,
            },
            Err(reason) => Outcome::Error(reason.clone()),
        };
        let object = self.rows[current.row].target.object;
        self.finish(outcome);
        // the save's answer lists the object when it is its last script
        // (and no other listing waits for the poll); otherwise the poll
        // does, once the last one has its result
        if self.object_finished(object) {
            self.saved_unlisted.retain(|&o| o != object);
        } else if !self.saved_unlisted.contains(&object) {
            self.saved_unlisted.push(object);
        }
        true
    }

    /// The whole queue as text, for the clipboard.
    pub fn report(&self) -> String {
        let mut out = String::new();
        for row in &self.rows {
            out.push_str(&row.text());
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
        q.add(q.target, [script(1, 0, false, false), script(2, SLUA, true, false)]);
        assert!(q.poll(Instant::now(), |_| None).is_empty());
        assert!(q.finished());
        assert_eq!(q.rows[0].outcome, Some(Outcome::Skipped(Skip::Permissions)));
        assert_eq!(q.rows[1].outcome, Some(Outcome::Skipped(Skip::Language)));
        // SLua source compiles only to luau, LSL to the three others
        assert!(compatible(CompileTarget::Luau, SLUA) && !compatible(CompileTarget::Luau, 0));
        assert!(compatible(CompileTarget::LslLuau, 0) && !compatible(CompileTarget::LslLuau, SLUA));
    }

    /// A script saved while its object still had one to go, which is then
    /// skipped: the object is listed once all the same, for the item id the
    /// save gave, and only once.
    #[test]
    fn an_object_saved_then_ended_by_a_skip_is_listed_once() {
        let now = Instant::now();
        let mut q = queue(CompileTarget::Mono, false);
        q.add(q.target, [script(1, 0, true, false), script(2, SLUA, true, false)]);
        let door = q.rows[0].target.object;
        assert_eq!(next(&mut q, now), vec![Need::AskRunning(q.rows[0].target)]);
        let [Need::Load { request, .. }] = next(&mut q, now)[..] else {
            panic!()
        };
        assert!(q.loaded(request, Ok("default {}".into()), now));
        let [Need::Save { request, .. }] = next(&mut q, now)[..] else {
            panic!()
        };
        assert!(q.saved(request, &saved(true, &[])));
        assert!(!q.object_finished(door), "its other script is still to come");
        assert_eq!(q.poll(now, |_| Some(false)), vec![Need::ListSaved(door)]);
        assert_eq!(q.rows[1].outcome, Some(Outcome::Skipped(Skip::Language)));
        assert!(q.poll(now, |_| Some(false)).is_empty());
    }

    /// An object whose last script ends with a save is listed by that
    /// save's answer only: the poll does not list it a second time, even
    /// when an earlier save of it had left it waiting.
    #[test]
    fn an_object_ended_by_a_save_is_not_listed_again_by_the_poll() {
        let now = Instant::now();
        let mut q = queue(CompileTarget::Mono, false);
        q.add(q.target, [script(1, 0, true, false), script(2, 0, true, false)]);
        for row in 0..2 {
            assert_eq!(next(&mut q, now), vec![Need::AskRunning(q.rows[row].target)]);
            let [Need::Load { request, .. }] = next(&mut q, now)[..] else {
                panic!()
            };
            assert!(q.loaded(request, Ok("default {}".into()), now));
            let [Need::Save { request, .. }] = next(&mut q, now)[..] else {
                panic!()
            };
            assert!(q.saved(request, &saved(true, &[])));
        }
        assert!(q.finished());
        assert!(q.poll(now, |_| Some(false)).is_empty());
    }

    #[test]
    fn a_script_is_saved_again_as_it_is_and_keeps_its_running_state() {
        let now = Instant::now();
        let mut q = queue(CompileTarget::Lsl2, false);
        q.add(q.target, [script(1, 0, true, false)]);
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
        q.add(q.target, [script(1, 0, true, false), script(2, 0, true, false)]);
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
        // only the failure goes through again, found in a fresh listing
        // under the item id its save gave it
        let door = Uuid::from_u128(100);
        q.queue_object(door, "Door".into(), CompileTarget::Mono, Redo::Failed);
        assert!(!q.finished(), "the object is listed first");
        let mut moved = script(1, 0, true, false);
        moved.target.item = Uuid::from_u128(11);
        q.listed(door, vec![moved, script(2, 0, true, false)]);
        let needs = next(&mut q, now);
        assert!(q.rows[0].outcome.is_none() && q.rows[1].outcome.is_some());
        assert_eq!(q.rows[0].target.item, Uuid::from_u128(11));
        assert_eq!(needs, vec![Need::AskRunning(q.rows[0].target)]);
    }

    /// Runs the script under way to a save, compiled.
    fn compile_current(q: &mut Recompile, now: Instant) -> ScriptOptions {
        let [Need::Load { request, .. }] = next(q, now)[..] else { panic!() };
        q.loaded(request, Ok("x".into()), now);
        let [Need::Save { request, options, .. }] = next(q, now)[..] else {
            panic!()
        };
        q.saved(request, &saved(true, &[]));
        options
    }

    fn object(n: u128, scripts: &[u128]) -> (Uuid, Vec<Candidate>) {
        let id = Uuid::from_u128(n);
        let list = scripts
            .iter()
            .map(|s| Candidate {
                target: ScriptTarget {
                    object: id,
                    item: Uuid::from_u128(*s),
                },
                object: format!("Object {n}"),
                ..script(*s, 0, true, false)
            })
            .collect();
        (id, list)
    }

    #[test]
    fn each_object_compiles_for_its_own_target_and_can_be_taken_out() {
        let now = Instant::now();
        let mut q = queue(CompileTarget::Mono, false);
        let (door, door_scripts) = object(100, &[1, 2]);
        let (lamp, lamp_scripts) = object(200, &[3]);
        q.queue_object(door, "Door".into(), CompileTarget::Mono, Redo::All);
        q.queue_object(lamp, "Lamp".into(), CompileTarget::Lsl2, Redo::All);
        q.listed(door, door_scripts);
        q.listed(lamp, lamp_scripts);
        // the door's first script, then the door goes while its second is
        // under way: the lamp's row keeps going, in its new place
        next(&mut q, now);
        assert_eq!(compile_current(&mut q, now).compile, CompileTarget::Mono);
        assert_eq!(next(&mut q, now), vec![Need::AskRunning(q.rows[1].target)]);
        assert!(q.busy(door));
        q.remove_object(door);
        assert!(!q.busy(door) && q.objects.len() == 1);
        assert_eq!(q.rows.len(), 1);
        next(&mut q, now);
        assert_eq!(compile_current(&mut q, now).compile, CompileTarget::Lsl2, "the lamp's own target");
        assert!(q.finished());
    }

    #[test]
    fn an_object_listed_again_while_its_script_is_under_way_waits_for_it() {
        let now = Instant::now();
        let mut q = queue(CompileTarget::Mono, false);
        let (door, scripts) = object(100, &[1, 2]);
        q.queue_object(door, "Door".into(), CompileTarget::Mono, Redo::All);
        q.listed(door, scripts.clone());
        next(&mut q, now);
        let first = q.rows[0].id;
        // listed again for Legacy, with a script added since
        q.queue_object(door, "Door".into(), CompileTarget::Lsl2, Redo::All);
        let (_, again) = object(100, &[1, 2, 4]);
        q.listed(door, again.clone());
        assert!(matches!(q.objects[0].listing, Listing::Stale(Redo::All)));
        assert_eq!(
            compile_current(&mut q, now).compile,
            CompileTarget::Mono,
            "the run under way ends as it began"
        );
        assert_eq!(q.rows.len(), 2, "the listing may be from before that save");
        q.poll(now, |_| None);
        assert_eq!(q.relist, vec![(door, "Door".to_string())], "so it is listed once more");
        assert_eq!(q.rows.len(), 2);
        q.relist.clear();
        q.listed(door, again);
        q.poll(now, |_| None);
        assert_eq!(q.rows.len(), 3, "then the fresh listing replaces the rows");
        assert!(q.rows.iter().all(|r| r.compile == CompileTarget::Lsl2 && r.id != first));
        compile_current(&mut q, now);
        for _ in 0..2 {
            next(&mut q, now);
            compile_current(&mut q, now);
        }
        assert!(q.finished());
        // a failure whose script is gone from the listing says so
        q.rows[0].outcome = Some(Outcome::Error("x".into()));
        q.queue_object(door, "Door".into(), CompileTarget::Lsl2, Redo::Failed);
        q.listed(door, vec![]);
        q.poll(now, |_| None);
        assert_eq!(
            q.rows[0].outcome,
            Some(Outcome::Error(aurora_i18n::tr!("script-queue-script-gone").into()))
        );
    }

    #[test]
    fn a_save_sent_for_an_object_taken_out_is_still_answered() {
        let now = Instant::now();
        let mut q = queue(CompileTarget::Mono, false);
        let (door, scripts) = object(100, &[1]);
        q.queue_object(door, "Door".into(), CompileTarget::Mono, Redo::All);
        q.listed(door, scripts);
        next(&mut q, now);
        let [Need::Load { request, .. }] = next(&mut q, now)[..] else {
            panic!()
        };
        q.loaded(request, Ok("x".into()), now);
        let [Need::Save { request, .. }] = next(&mut q, now)[..] else {
            panic!()
        };
        q.remove_object(door);
        // the answer is still the queue's (logged, not given to an editor)
        assert!(q.owns(request));
        assert!(q.saved(request, &saved(false, &["(1, 1) : ERROR : Syntax error"])));
        assert!(!q.owns(request) && !q.saved(request, &saved(true, &[])), "once");
        assert!(q.finished());
    }

    /// A script whose running state does not come (listed under an id the
    /// simulator no longer knows) has its object listed again and is asked
    /// anew, by the id its row follows to.
    #[test]
    fn a_running_state_that_does_not_come_lists_the_object_again() {
        let now = Instant::now();
        let mut q = queue(CompileTarget::Mono, false);
        let (door, scripts) = object(100, &[1]);
        q.queue_object(door, "Door".into(), CompileTarget::Mono, Redo::All);
        q.listed(door, scripts);
        let first = q.poll(now, |_| None);
        let old = q.rows[0].target;
        assert_eq!(first, vec![Need::AskRunning(old)]);
        assert!(q.poll(now + RUNNING_WAIT / 2, |_| None).is_empty(), "not yet");
        let later = now + RUNNING_WAIT;
        assert_eq!(q.poll(later, |_| None), vec![Need::Relist(door), Need::AskRunning(old)]);
        // the listing comes: the row follows its script
        let new = ScriptTarget {
            object: door,
            item: Uuid::from_u128(77),
        };
        q.rows[0].target = new;
        assert_eq!(
            q.poll(later + RUNNING_WAIT, |_| None),
            vec![Need::Relist(door), Need::AskRunning(new)]
        );
        // answered: it goes on
        assert!(matches!(q.poll(later + RUNNING_WAIT, |_| Some(true))[..], [Need::Load { .. }]));
    }

    /// A save let go whose answer never comes (a teleport, the region gone)
    /// is given up after `STEP_TIMEOUT`, so a closed window's queue goes.
    #[test]
    fn a_child_prim_knows_its_linkset_and_a_root_does_not() {
        let (root, child) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let mut q = Recompile::new(CompileTarget::Mono, Default::default(), Uuid::nil(), String::new());
        q.queue_object(root, "HUD".into(), CompileTarget::Mono, Redo::All);
        q.queue_object(child, "Hanger".into(), CompileTarget::Mono, Redo::All);
        q.set_linkset(root, root, "HUD".into());
        q.set_linkset(child, root, "HUD".into());
        assert_eq!(q.objects[0].linkset, None);
        assert_eq!(q.objects[0].linkset_id(), root);
        assert_eq!(q.objects[1].linkset, Some((root, "HUD".to_string())));
        assert_eq!(q.objects[1].linkset_id(), root);
        // listed again, a prim keeps its linkset
        q.queue_object(child, "Hanger".into(), CompileTarget::Lsl2, Redo::All);
        assert_eq!(q.objects[1].linkset_id(), root);
    }

    #[test]
    fn a_save_let_go_without_an_answer_is_given_up() {
        let now = Instant::now();
        let mut q = queue(CompileTarget::Mono, false);
        let (door, scripts) = object(100, &[1]);
        q.queue_object(door, "Door".into(), CompileTarget::Mono, Redo::All);
        q.listed(door, scripts);
        next(&mut q, now);
        let [Need::Load { request, .. }] = next(&mut q, now)[..] else {
            panic!()
        };
        q.loaded(request, Ok("x".into()), now);
        let [Need::Save { request, .. }] = next(&mut q, now)[..] else {
            panic!()
        };
        assert!(q.closing(), "waits for the answer");
        assert!(q.expire_let_go(Instant::now()), "still within its time");
        assert!(!q.expire_let_go(Instant::now() + STEP_TIMEOUT + Duration::from_secs(1)));
        assert!(!q.owns(request), "given up");
    }

    /// An object taken out while it waits to be listed once more is not
    /// listed: its relist goes with it.
    #[test]
    fn an_object_taken_out_is_not_listed_once_more() {
        let now = Instant::now();
        let mut q = queue(CompileTarget::Mono, false);
        let (door, scripts) = object(100, &[1, 2]);
        q.queue_object(door, "Door".into(), CompileTarget::Mono, Redo::All);
        q.listed(door, scripts.clone());
        next(&mut q, now);
        q.queue_object(door, "Door".into(), CompileTarget::Lsl2, Redo::All);
        q.listed(door, scripts);
        compile_current(&mut q, now);
        q.poll(now, |_| None);
        assert_eq!(q.relist, vec![(door, "Door".to_string())]);
        q.remove_object(door);
        assert!(q.relist.is_empty());
    }

    /// A script to open is found again by its name once a run made its
    /// object's rows anew; an object is finished once each script has its
    /// result.
    #[test]
    fn a_row_is_found_again_by_its_name_and_an_object_finishes() {
        let now = Instant::now();
        let mut q = queue(CompileTarget::Mono, false);
        let (door, scripts) = object(100, &[1, 2]);
        q.queue_object(door, "Door".into(), CompileTarget::Mono, Redo::All);
        q.listed(door, scripts.clone());
        next(&mut q, now);
        let (first, name) = (q.rows[0].id, q.rows[0].script.clone());
        assert_eq!(q.find_row(door, &name), Some(first));
        assert!(!q.object_finished(door));
        compile_current(&mut q, now);
        assert!(!q.object_finished(door), "one script left");
        next(&mut q, now);
        compile_current(&mut q, now);
        assert!(q.object_finished(door));
        q.queue_object(door, "Door".into(), CompileTarget::Mono, Redo::All);
        q.listed(door, scripts);
        q.poll(now, |_| None);
        let found = q.find_row(door, &name).expect("found again");
        assert_ne!(found, first, "its new row");
        // a name twice cannot be told
        q.rows[1].script = name.clone();
        assert_eq!(q.find_row(door, &name), None);
        // gone from the tree: finished, listed once for its new ids
        q.remove_object(door);
        assert!(q.object_finished(door));
    }

    #[test]
    fn a_window_closed_while_a_script_compiles_waits_for_its_answer() {
        let now = Instant::now();
        let mut q = queue(CompileTarget::Mono, false);
        let (door, scripts) = object(100, &[1, 2]);
        q.queue_object(door, "Door".into(), CompileTarget::Mono, Redo::All);
        q.listed(door, scripts);
        next(&mut q, now);
        let [Need::Load { request, .. }] = next(&mut q, now)[..] else {
            panic!()
        };
        q.loaded(request, Ok("x".into()), now);
        let [Need::Save { request, .. }] = next(&mut q, now)[..] else {
            panic!()
        };
        assert!(q.closing(), "the sent save is still to come");
        assert!(q.objects.is_empty() && q.rows.is_empty());
        assert!(q.saved(request, &saved(true, &[])));
        assert!(!q.waiting());
        // nothing sent: nothing to wait for
        let mut idle = queue(CompileTarget::Mono, false);
        let (gate, scripts) = object(200, &[3]);
        idle.queue_object(gate, "Gate".into(), CompileTarget::Mono, Redo::All);
        idle.listed(gate, scripts);
        assert!(!idle.closing());
    }

    #[test]
    fn an_object_whose_contents_do_not_come_keeps_its_rows() {
        let mut q = queue(CompileTarget::Mono, false);
        let (door, _) = object(100, &[]);
        q.queue_object(door, "Door".into(), CompileTarget::Mono, Redo::All);
        assert!(!q.finished());
        q.missed(door);
        assert!(q.finished() && matches!(q.objects[0].listing, Listing::Missed));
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
            q.add(q.target, [script(1, 0, true, true)]);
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
        q.add(q.target, [script(1, 0, true, false)]);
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
    fn a_script_uploaded_as_it_is_keeps_its_uploaded_text() {
        let now = Instant::now();
        let wrapped = "//start_unprocessed_text\n/*default {}*/\n//end_unprocessed_text\ndefault { }\n";
        for (text, kept) in [(wrapped, Some(wrapped)), ("default {}\n", None)] {
            let mut q = queue(CompileTarget::Mono, false);
            q.add(q.target, [script(1, 0, true, false)]);
            next(&mut q, now);
            let [Need::Load { request, .. }] = next(&mut q, now)[..] else {
                panic!()
            };
            q.loaded(request, Ok(text.into()), now);
            let [Need::Save { ref source, .. }] = next(&mut q, now)[..] else {
                panic!()
            };
            assert_eq!(source, text, "uploaded as it is");
            assert!(!q.rows[0].preprocessed);
            assert_eq!(q.rows[0].uploaded.as_deref(), Some(text), "the uploaded text is kept");
            let read_in = q.rows[0].uploaded.clone().filter(|u| preprocessor::decode(u) != *u);
            assert_eq!(read_in.as_deref(), kept, "errors read in the uploaded text");
        }
    }

    fn revision(asset: Uuid) -> Revision {
        Revision { asset, saves: 0 }
    }

    /// The first script of `q`, read from `asset`, up to its save.
    fn to_its_save(q: &mut Recompile, asset: Uuid, text: &str, now: Instant) -> Uuid {
        let needs = next(q, now);
        let [Need::Load { request, .. }] = needs[..] else {
            panic!("{needs:?}")
        };
        assert!(q.reading(request, revision(asset)));
        assert!(q.loaded(request, Ok(text.into()), now));
        let needs = next(q, now);
        let [Need::Save { request, ref source, .. }] = needs[..] else {
            panic!("{needs:?}")
        };
        assert_eq!(source, text);
        request
    }

    /// Saved (or replaced) between its read and its save: read again, and
    /// only the newer text is sent.
    #[test]
    fn a_script_changed_since_it_was_read_is_read_again() {
        let now = Instant::now();
        let (older, newer) = (Uuid::from_u128(50), Uuid::from_u128(51));
        let mut q = queue(CompileTarget::Lsl2, false);
        q.add(q.target, [script(1, 0, true, false)]);
        next(&mut q, now);
        let save = to_its_save(&mut q, older, "older", now);
        assert_eq!(q.compiles_for(save), Some(CompileTarget::Lsl2));
        assert!(!q.outdated(save, revision(older)));
        assert!(q.outdated(save, revision(newer)));
        q.start_over(now);
        assert!(!q.owns(save) && q.rows[0].uploaded.is_none());
        assert_eq!(q.step_of(0), Step::Checking);
        // its running state is asked again by the app: nothing before it
        assert!(q.poll(now, |_| None).is_empty());
        let save = to_its_save(&mut q, newer, "newer", now);
        assert!(!q.outdated(save, revision(newer)));
        assert!(q.saved(save, &saved(true, &[])));
        assert!(q.finished());
    }

    /// Saved by its editor while its experience is asked: the text that
    /// follows is another revision's, so both are read again.
    #[test]
    fn a_script_saved_while_its_experience_is_asked_starts_over() {
        let now = Instant::now();
        let (older, newer) = (Uuid::from_u128(50), Uuid::from_u128(51));
        let none = || ScriptExperiences {
            associated: Ok(Uuid::nil()),
            available: Ok(Vec::new()),
        };
        let mut q = queue(CompileTarget::Lsl2, false);
        q.add(q.target, [script(1, 0, true, true)]);
        next(&mut q, now);
        for (asked, loaded) in [(older, newer), (newer, newer)] {
            let [Need::Experiences { request, .. }] = next(&mut q, now)[..] else {
                panic!()
            };
            assert!(q.reading(request, revision(asked)));
            assert!(q.experiences(request, none(), now));
            let [Need::Load { request, .. }] = next(&mut q, now)[..] else {
                panic!()
            };
            assert_eq!(q.reading(request, revision(loaded)), asked == loaded);
            if asked != loaded {
                q.start_over(now);
                assert!(!q.owns(request));
            }
        }
        assert_eq!(q.step_of(0), Step::Loading);
    }

    /// An editor's save that ended before the recompile's answer came.
    #[test]
    fn a_save_followed_by_a_newer_one_is_superseded() {
        let now = Instant::now();
        let [read, newer, given] = [50, 51, 52].map(Uuid::from_u128);
        let (door, scripts) = object(100, &[1]);
        let mut q = queue(CompileTarget::Lsl2, false);
        q.queue_object(door, "Door".into(), CompileTarget::Lsl2, Redo::All);
        q.listed(door, scripts);
        next(&mut q, now);
        let save = to_its_save(&mut q, read, "text", now);
        for _ in 0..2 {
            assert!(!q.superseded(save, revision(read), given), "as it was read");
            assert!(!q.superseded(save, revision(given), given), "a listing told it already");
            assert!(q.superseded(save, revision(newer), given));
            // the same once its object is taken out
            q.remove_object(door);
        }
    }

    /// A listing without asset ids (nil before and after) does not hide a
    /// save by the editor.
    #[test]
    fn a_save_is_told_without_asset_ids() {
        let now = Instant::now();
        let (before, after) = (
            revision(Uuid::nil()),
            Revision {
                asset: Uuid::nil(),
                saves: 1,
            },
        );
        let given = Uuid::from_u128(52);
        let mut q = queue(CompileTarget::Lsl2, false);
        q.add(q.target, [script(1, 0, true, false)]);
        next(&mut q, now);
        let [Need::Load { request, .. }] = next(&mut q, now)[..] else {
            panic!()
        };
        assert!(q.reading(request, before));
        assert!(!q.reading(request, after), "saved before its text was asked");
        q.start_over(now);
        let save = to_its_save(&mut q, Uuid::nil(), "older", now);
        assert!(!q.outdated(save, before));
        assert!(q.outdated(save, after));
        assert!(!q.superseded(save, before, given));
        assert!(q.superseded(save, after, given));
    }

    /// Before its first listing an object has no row, and is not done.
    #[test]
    fn an_object_waiting_for_its_listing_needs_its_contents() {
        let now = Instant::now();
        let (door, scripts) = object(100, &[1]);
        let mut q = queue(CompileTarget::Lsl2, false);
        assert!(!q.needs_contents(door));
        q.queue_object(door, "Door".into(), CompileTarget::Lsl2, Redo::All);
        assert!(q.needs_contents(door), "asked for");
        q.listed(door, scripts);
        assert!(q.needs_contents(door), "listed, its rows not made yet");
        next(&mut q, now);
        q.abandon("no".into());
        assert!(!q.needs_contents(door));
        q.queue_object(door, "Door".into(), CompileTarget::Lsl2, Redo::All);
        q.missed(door);
        assert!(!q.needs_contents(door));
    }

    /// Taken out while a script of it compiles, then added again: the
    /// listing the older save is owed comes at the end of the new run, even
    /// when that run saves nothing.
    #[test]
    fn an_object_added_again_is_still_listed_for_its_older_save() {
        let now = Instant::now();
        let (door, scripts) = object(100, &[1]);
        let mut q = queue(CompileTarget::Lsl2, false);
        q.queue_object(door, "Door".into(), CompileTarget::Lsl2, Redo::All);
        q.listed(door, scripts.clone());
        next(&mut q, now);
        let save = to_its_save(&mut q, Uuid::from_u128(50), "text", now);
        q.remove_object(door);
        q.queue_object(door, "Door".into(), CompileTarget::Lsl2, Redo::All);
        q.listed(door, scripts);
        next(&mut q, now);
        assert!(q.saved(save, &saved(true, &[])));
        assert!(!q.object_finished(door), "the app does not list it yet");
        q.abandon("no".into());
        assert_eq!(next(&mut q, now), [Need::ListSaved(door)]);
        assert!(next(&mut q, now).is_empty(), "once");
    }

    #[test]
    fn a_save_without_a_verdict_is_not_counted_as_compiled() {
        let now = Instant::now();
        let mut q = queue(CompileTarget::Mono, false);
        q.add(q.target, [script(1, 0, true, false)]);
        next(&mut q, now);
        let save = to_its_save(&mut q, Uuid::from_u128(50), "default {}", now);
        let result = saved(true, &[]).map(|s| ScriptSaved { checked: false, ..s });
        assert!(q.saved(save, &result));
        assert_eq!(q.rows[0].outcome, Some(Outcome::Saved { warnings: vec![] }));
    }

    /// Asked again for another target, its contents do not come: what had
    /// not started does not run for the older one, and can be run again.
    #[test]
    fn scripts_not_started_do_not_run_when_the_new_listing_does_not_come() {
        let now = Instant::now();
        let mut q = queue(CompileTarget::Mono, false);
        let (door, scripts) = object(100, &[1, 2]);
        q.queue_object(door, "Door".into(), CompileTarget::Mono, Redo::All);
        q.listed(door, scripts);
        next(&mut q, now);
        q.queue_object(door, "Door".into(), CompileTarget::Lsl2, Redo::All);
        q.missed(door);
        assert_eq!(q.rows[0].outcome, None, "the one under way goes on");
        assert!(q.rows[1].outcome.as_ref().is_some_and(Outcome::retryable));
        let save = to_its_save(&mut q, Uuid::from_u128(50), "default {}", now);
        assert!(q.saved(save, &saved(true, &[])));
        assert!(q.finished());
    }

    /// Closed between two scripts of an object: it is still to be listed.
    #[test]
    fn a_queue_closed_half_way_tells_what_it_had_to_list() {
        let now = Instant::now();
        let mut q = queue(CompileTarget::Mono, false);
        let (door, scripts) = object(100, &[1, 2]);
        q.queue_object(door, "Door".into(), CompileTarget::Mono, Redo::All);
        q.listed(door, scripts);
        next(&mut q, now);
        let save = to_its_save(&mut q, Uuid::from_u128(50), "default {}", now);
        assert!(q.saved(save, &saved(true, &[])));
        assert_eq!(q.take_unlisted(), [door]);
        assert!(!q.closing());
    }

    /// The includes read from disk, turned off while the window is open.
    #[test]
    fn a_setting_turned_off_is_off_for_the_scripts_to_come() {
        let now = Instant::now();
        let mut q = queue(CompileTarget::Mono, true);
        q.add(q.target, [script(1, 0, true, false)]);
        q.set_settings(&ScriptSettings {
            preprocessor: false,
            ..ScriptSettings::default()
        });
        next(&mut q, now);
        to_its_save(&mut q, Uuid::from_u128(50), "default {}", now);
        assert!(!q.rows[0].preprocessed);
    }

    #[test]
    fn a_step_without_an_answer_times_out() {
        let now = Instant::now();
        let mut q = queue(CompileTarget::Mono, false);
        q.add(q.target, [script(1, 0, true, false)]);
        q.poll(now, |_| None);
        q.poll(now + STEP_TIMEOUT + Duration::from_secs(1), |_| None);
        assert!(matches!(q.rows[0].outcome, Some(Outcome::Error(_))));
        assert!(q.finished());
    }
}
