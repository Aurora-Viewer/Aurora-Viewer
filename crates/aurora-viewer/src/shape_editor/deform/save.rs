// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llmeshrepository.cpp, newview/llappearancemgr.cpp
//     Copyright (C) 2010-2017, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.
// The Advanced Deformation feature was designed by novamcdowell (McDowells),
// Copyright (C) 2026, contributed by the author under GPL-3.0-or-later.

//! Saving the appearance with Advanced Deformation: the regular Save of the
//! Shape Studio, which also brings the body deformer up to date.
//!
//! `plan` decides from the edited values, the record and what is worn
//! whether anything has to happen to the deformer: nothing, take ours off,
//! wear one Aurora already made, or make a new one. A new one goes through
//! the steps below; each reply moves the `Saver` on, and it returns the
//! effects for the app to carry out (`Out`). The order keeps every state
//! consistent: nothing is uploaded before the user accepts the server's
//! fee; the paid deformer is recorded at once (a later failure reuses it,
//! never pays again); the new one is worn next to what is worn (ATTACHMENT
//! ADD) before the previous Aurora deformer comes off; the shape is saved
//! last. Other attachments are never touched.
//!
//! 1. folders Aurora › Appearance › Body Deformers (made when missing)
//! 2. fee query (NewFileAgentInventory, the regular mesh upload)
//! 3. the user's yes to the fee shown by the server
//! 4. upload; the item and asset are recorded
//! 5. wear the new deformer, wait until it is worn
//! 6. take off the previous Aurora deformers
//! 7. save the shape (when it changed), then the record

use super::store::{Deformer, Store};
use aurora_net::{
    NetCommand,
    inventory::{
        mesh_upload,
        operations::{Mutation, Operation, Reply},
        upload::{Error, Receipt},
    },
};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// The folder path of the deformers, from the inventory root. Inventory
/// folder names stay in English (AGENTS.md: preserve folder names).
pub const FOLDERS: [&str; 3] = ["Aurora", "Appearance", "Body Deformers"];
/// How long a wear may take before the save reports it.
pub const WEAR_TIMEOUT: Duration = Duration::from_secs(45);

/// What has to happen to the deformer for this save.
#[derive(Clone, Debug, PartialEq)]
pub enum Plan {
    /// No deformer change: only the shape is saved.
    ShapeOnly,
    /// Advanced Deformation off or neutral: our worn deformers come off.
    Remove { detach: Vec<Uuid> },
    /// Aurora already made a deformer with these overrides: wear it.
    Reuse { item: Uuid, detach: Vec<Uuid> },
    /// A new deformer has to be made (a paid upload).
    Upload { detach: Vec<Uuid> },
    /// Refused before anything is spent.
    Refuse(String),
}

/// Why a save may not make, wear or take off a deformer for the shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The shape item is not in the inventory (yet): its rights are unknown.
    Unknown,
    /// The edited shape is not the one worn now.
    NotWorn,
    /// The shape does not let this account modify it. Copy alone is not
    /// enough: a deformer is made for one shape and changes how it looks.
    NoModify,
}

impl Refusal {
    /// The message the Studio shows.
    pub fn text(self) -> &'static str {
        match self {
            Refusal::NoModify => aurora_i18n::tr!("shape-deform-error-no-modify"),
            Refusal::NotWorn | Refusal::Unknown => aurora_i18n::tr!("shape-deform-error-shape-unknown"),
        }
    }
}

/// Whether this account may save Advanced Deformation for the shape item
/// `shape`: it must be the worn shape and grant modify, as the shape's own
/// save asks (`ShapeEditor::save`, after LLPanelEditWearable, which edits a
/// wearable only when LLAgentWearables::isWearableModifiable, that is
/// LLPermissions::allowModifyBy, indra/newview/llagentwearables.cpp). The
/// rights come from the shared rule (`actions::agent_mask`); anything not
/// known refuses. Checked by the save itself, before any fee query,
/// upload, wear or take-off, for Save and Save As alike, whatever the
/// values came from (edited, restored from the record, recovered).
pub fn shape_permission(shape: Option<&aurora_net::inventory::InvItem>, agent: Uuid, worn: Option<Uuid>) -> Result<(), Refusal> {
    use crate::world::inventory::actions;
    let Some(shape) = shape else {
        return Err(Refusal::Unknown);
    };
    if shape.id.is_nil() || agent.is_nil() {
        return Err(Refusal::Unknown);
    }
    if worn != Some(shape.id) {
        return Err(Refusal::NotWorn);
    }
    if actions::agent_mask(shape, agent) & actions::MODIFY == 0 {
        return Err(Refusal::NoModify);
    }
    Ok(())
}

pub struct PlanInputs<'a> {
    pub store: &'a Store,
    pub enabled: bool,
    pub neutral: bool,
    pub fingerprint: &'a str,
    /// Our deformer items worn now.
    pub worn_ours: &'a [Uuid],
    pub exists: &'a dyn Fn(&Uuid) -> bool,
    /// Attachments worn, and the account's limit.
    pub attachments: usize,
    pub attachment_limit: usize,
}

pub fn plan(i: &PlanInputs) -> Plan {
    if !i.enabled || i.neutral {
        return if i.worn_ours.is_empty() {
            Plan::ShapeOnly
        } else {
            Plan::Remove {
                detach: i.worn_ours.to_vec(),
            }
        };
    }
    if let [worn] = i.worn_ours
        && i.store.by_item(worn).is_some_and(|d| d.fingerprint == i.fingerprint)
    {
        return Plan::ShapeOnly;
    }
    // one more attachment only when none of ours comes off for it
    let full = i.worn_ours.is_empty() && i.attachments >= i.attachment_limit;
    if let Some(found) = i.store.reusable(i.fingerprint, i.exists) {
        let item = found.item;
        if full && !i.worn_ours.contains(&item) {
            return Plan::Refuse(aurora_i18n::tr!("shape-deform-attachments-full").into());
        }
        return Plan::Reuse {
            item,
            detach: i.worn_ours.iter().copied().filter(|w| *w != item).collect(),
        };
    }
    if full {
        return Plan::Refuse(aurora_i18n::tr!("shape-deform-attachments-full").into());
    }
    Plan::Upload {
        detach: i.worn_ours.to_vec(),
    }
}

/// One effect for the app.
#[derive(Debug)]
pub enum Out {
    Send(NetCommand),
    /// Wear an object next to what is worn (WearItem, replace off).
    Wear(Uuid),
    /// Take these attachments off (only ever our deformers).
    Detach(Vec<Uuid>),
    /// The deformer part is done: save the shape now (if it changed).
    SaveShape,
    /// Remember this deformer in the record (and write it).
    Record(Deformer),
    /// The save stopped; the slider values stay, Save can be pressed again.
    Failed(String),
}

/// The new deformer being made.
#[derive(Clone, Debug)]
pub struct Job {
    pub request: mesh_upload::Request,
    pub fingerprint: String,
    pub values: super::Values,
    pub shape: Uuid,
    pub detach: Vec<Uuid>,
}

#[derive(Debug, Default)]
pub enum Stage {
    #[default]
    Idle,
    /// Making the folder `FOLDERS[depth]` under `parent`.
    Folder {
        request: Uuid,
        asked: Uuid,
        depth: usize,
    },
    Quoting {
        request: Uuid,
    },
    /// Waiting for the user: the fee the server asked for.
    Confirm {
        request: Uuid,
        token: Uuid,
        cost: i32,
    },
    Uploading {
        request: Uuid,
    },
    Wearing {
        item: Uuid,
        since: Instant,
        detach: Vec<Uuid>,
    },
}

/// A deformer upload the server did not confirm either way.
#[derive(Clone, Debug, PartialEq)]
pub struct Uncertain {
    pub name: String,
    pub since: i64,
    pub fingerprint: String,
    pub values: super::Values,
    pub shape: Uuid,
}

#[derive(Default)]
pub struct Saver {
    pub stage: Stage,
    job: Option<Job>,
    /// An upload whose outcome the server did not confirm: before paying
    /// again, an item of this name made since is looked for and reused.
    pub uncertain: Option<Uncertain>,
}

impl Saver {
    pub fn busy(&self) -> bool {
        !matches!(self.stage, Stage::Idle)
    }

    /// The fee waiting for the user's answer.
    pub fn fee(&self) -> Option<i32> {
        match self.stage {
            Stage::Confirm { cost, .. } => Some(cost),
            _ => None,
        }
    }

    /// Starts the save of `plan`. A new deformer needs its folders first:
    /// `folder` is the deepest existing one and how many levels of
    /// `FOLDERS` it covers.
    pub fn start(&mut self, plan: Plan, job: Option<Job>, folder: (Uuid, usize), now: Instant) -> Vec<Out> {
        if self.busy() {
            return Vec::new();
        }
        match plan {
            Plan::ShapeOnly => vec![Out::SaveShape],
            Plan::Refuse(reason) => vec![Out::Failed(reason)],
            Plan::Remove { detach } => vec![Out::Detach(detach), Out::SaveShape],
            Plan::Reuse { item, detach } => {
                self.stage = Stage::Wearing { item, since: now, detach };
                vec![Out::Wear(item)]
            }
            Plan::Upload { detach } => {
                let Some(mut job) = job else {
                    return vec![Out::Failed(aurora_i18n::tr!("shape-deform-error-invalid").into())];
                };
                job.detach = detach;
                self.job = Some(job);
                self.next_folder(folder.0, folder.1)
            }
        }
    }

    fn next_folder(&mut self, parent: Uuid, depth: usize) -> Vec<Out> {
        if parent.is_nil() {
            return self.fail(aurora_i18n::tr!("shape-deform-error-folder").into());
        }
        if depth >= FOLDERS.len() {
            return self.quote(parent);
        }
        let asked = Uuid::new_v4();
        let request = Uuid::new_v4();
        let change = Mutation {
            operations: vec![Operation::Folder {
                id: asked,
                parent,
                name: FOLDERS[depth].into(),
                type_default: -1,
            }],
            refresh: vec![parent, asked],
            ..Default::default()
        };
        self.stage = Stage::Folder { request, asked, depth };
        vec![Out::Send(NetCommand::EditInventory { request, change })]
    }

    /// The answer to a folder's creation.
    pub fn folder_created(&mut self, request: Uuid, result: &Result<Reply, String>) -> Option<Vec<Out>> {
        let Stage::Folder {
            request: asked_for,
            asked,
            depth,
        } = self.stage
        else {
            return None;
        };
        if asked_for != request {
            return None;
        }
        Some(match result {
            Ok(reply) => {
                let folder = reply.created.get(&asked).copied().unwrap_or(asked);
                self.next_folder(folder, depth + 1)
            }
            Err(reason) => {
                log::warn!("advanced deformation: folder not made: {reason}");
                self.fail(aurora_i18n::tr!("shape-deform-error-folder").into())
            }
        })
    }

    fn quote(&mut self, folder: Uuid) -> Vec<Out> {
        let Some(job) = &mut self.job else {
            return self.fail(aurora_i18n::tr!("shape-deform-error-invalid").into());
        };
        job.request.folder = folder;
        job.request.texture_folder = folder;
        // the query names the folder too: rebuild its LLSD with the real one
        job.request = rewrite_folder(&job.request, folder);
        let request = Uuid::new_v4();
        self.stage = Stage::Quoting { request };
        vec![Out::Send(NetCommand::QuoteMesh {
            request,
            upload: job.request.clone(),
        })]
    }

    /// The server's fee (or refusal) for the deformer.
    pub fn quoted(&mut self, request: Uuid, result: Result<mesh_upload::Quote, Error>) -> Option<Vec<Out>> {
        let Stage::Quoting { request: asked } = self.stage else {
            return None;
        };
        if asked != request {
            return None;
        }
        Some(match result {
            Ok(quote) => {
                self.stage = Stage::Confirm {
                    request,
                    token: quote.token,
                    cost: quote.cost,
                };
                Vec::new()
            }
            Err(error) => self.fail(error_text(error)),
        })
    }

    /// The user's answer to the fee. No: nothing was uploaded, the fee
    /// offer is released, the values stay.
    pub fn confirm(&mut self, yes: bool) -> Vec<Out> {
        let Stage::Confirm { request, token, .. } = self.stage else {
            return Vec::new();
        };
        if !yes {
            self.stage = Stage::Idle;
            self.job = None;
            return vec![
                Out::Send(NetCommand::DiscardMeshQuote(token)),
                Out::Failed(aurora_i18n::tr!("shape-deform-cancelled").into()),
            ];
        }
        self.stage = Stage::Uploading { request };
        vec![Out::Send(NetCommand::UploadMesh { request, token })]
    }

    /// The upload's receipt. The deformer is recorded at once: it is paid.
    pub fn uploaded(&mut self, request: Uuid, result: Result<Receipt, Error>, now: Instant, unix_now: i64) -> Option<Vec<Out>> {
        let Stage::Uploading { request: asked } = self.stage else {
            return None;
        };
        if asked != request {
            return None;
        }
        let job = self.job.take()?;
        Some(match result {
            Ok(receipt) => {
                self.uncertain = None;
                let item = receipt.item.id;
                let record = Deformer {
                    item,
                    asset: receipt.item.asset_id,
                    fingerprint: job.fingerprint.clone(),
                    shape: job.shape,
                    name: job.request.name.clone(),
                    values: job.values.clone(),
                    config_version: super::store::VERSION,
                    created: unix_now,
                    cost: receipt.cost,
                    // the app records it with this account's id
                    uploader: Uuid::nil(),
                };
                self.stage = Stage::Wearing {
                    item,
                    since: now,
                    detach: job.detach,
                };
                vec![Out::Record(record), Out::Wear(item)]
            }
            Err(error) => {
                if matches!(error, Error::Unknown | Error::Uncertain(_) | Error::Verification) {
                    self.uncertain = Some(Uncertain {
                        name: job.request.name.clone(),
                        since: unix_now - 5,
                        fingerprint: job.fingerprint.clone(),
                        values: job.values.clone(),
                        shape: job.shape,
                    });
                }
                self.fail(error_text(error))
            }
        })
    }

    /// Each frame while wearing: done once the item is worn. Then our
    /// previous deformers come off and the shape is saved.
    pub fn poll(&mut self, worn: &dyn Fn(&Uuid) -> bool, now: Instant) -> Vec<Out> {
        let Stage::Wearing { item, since, .. } = &self.stage else {
            return Vec::new();
        };
        if worn(item) {
            let Stage::Wearing { detach, .. } = std::mem::take(&mut self.stage) else {
                return Vec::new();
            };
            let mut out = Vec::new();
            if !detach.is_empty() {
                out.push(Out::Detach(detach));
            }
            out.push(Out::SaveShape);
            return out;
        }
        if now.duration_since(*since) > WEAR_TIMEOUT {
            return self.fail(aurora_i18n::tr!("shape-deform-error-wear").into());
        }
        Vec::new()
    }

    /// Before paying again for `fingerprint`: an object of the uncertain
    /// upload's name made since it, found in the deformers' folder, is that
    /// upload; it is recorded and reused instead.
    pub fn adopt_uncertain(&mut self, inv: &crate::world::inventory::Inventory, fingerprint: &str) -> Option<Deformer> {
        let uncertain = self.uncertain.as_ref().filter(|u| u.fingerprint == fingerprint)?;
        let (folder, depth) = existing_folder(inv);
        if depth < FOLDERS.len() {
            return None;
        }
        let item = inv
            .items
            .values()
            .filter(|i| i.parent == folder && i.name == uncertain.name && i.created_at >= uncertain.since && i.inv_type == 6)
            .max_by_key(|i| i.created_at)?;
        let record = Deformer {
            item: item.id,
            asset: item.asset_id,
            fingerprint: uncertain.fingerprint.clone(),
            shape: uncertain.shape,
            name: item.name.clone(),
            values: uncertain.values.clone(),
            config_version: super::store::VERSION,
            created: item.created_at,
            cost: 0,
            uploader: Uuid::nil(),
        };
        self.uncertain = None;
        Some(record)
    }

    fn fail(&mut self, reason: String) -> Vec<Out> {
        self.stage = Stage::Idle;
        self.job = None;
        vec![Out::Failed(reason)]
    }

    /// Abandons a save that waits on the user (the editor closes).
    pub fn abandon(&mut self) -> Vec<Out> {
        match self.stage {
            Stage::Confirm { .. } => self.confirm(false),
            Stage::Folder { .. } | Stage::Quoting { .. } => {
                self.stage = Stage::Idle;
                self.job = None;
                Vec::new()
            }
            // a paid upload or a wear in progress finishes on its own
            _ => Vec::new(),
        }
    }
}

/// The folder ids inside the fee query's LLSD follow the folder made after
/// the request was built.
fn rewrite_folder(request: &mesh_upload::Request, folder: Uuid) -> mesh_upload::Request {
    let mut out = request.clone();
    if let Ok(mut query) = aurora_llsd::from_xml(&request.query) {
        query.insert("folder_id", aurora_llsd::Llsd::Uuid(folder));
        query.insert("texture_folder_id", aurora_llsd::Llsd::Uuid(folder));
        out.query = std::sync::Arc::new(aurora_llsd::to_xml(&query));
    }
    out
}

/// The user's words for an upload failure.
pub fn error_text(error: Error) -> String {
    let reason = match error {
        Error::MeshPermission => aurora_i18n::tr!("shape-deform-error-permission"),
        Error::Rejected | Error::Refused(_) | Error::PriceChanged(_) => aurora_i18n::tr!("shape-deform-error-refused"),
        Error::Unknown | Error::Uncertain(_) | Error::Verification => aurora_i18n::tr!("shape-deform-error-unknown"),
        Error::Invalid | Error::Unavailable | Error::Response => aurora_i18n::tr!("shape-deform-error-unavailable"),
    };
    aurora_i18n::tr!("shape-deform-error-upload", reason = reason)
}

/// The deepest existing folder of `FOLDERS` and how many levels it covers.
pub fn existing_folder(inv: &crate::world::inventory::Inventory) -> (Uuid, usize) {
    let mut parent = inv.root;
    for (depth, name) in FOLDERS.iter().enumerate() {
        match crate::ao::inventory::child(inv, parent, name) {
            Some(folder) => parent = folder,
            None => return (parent, depth),
        }
    }
    (parent, FOLDERS.len())
}
