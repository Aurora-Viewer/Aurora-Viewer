// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloatermodelpreview.cpp, newview/llfloatermodelpreview.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! LiveMesh objects in the import queue. An object Blender (or Maya) streams
//! is listed in the queue's "Live from Blender" group; once added, its row
//! follows the object (human design, 2026-12-04): when the object has been
//! still for `QUIET`, the viewer asks Blender for its levels again and the
//! row takes them, keeping the settings chosen in the window. The row stops
//! following while its price is asked, while the price confirmation is open
//! (the snapshot of the 2026-11-28 design) and during the upload, so what is
//! paid for is what was priced. No quote or paid request is sent here
//! (LLFloaterModelPreview's separate calculate/upload steps,
//! indra/newview/llfloatermodelpreview.cpp).
use super::*;
use std::time::{Duration, Instant};

/// How long an object stays unchanged in Blender before its row asks for
/// new levels: a drag in Blender sends many revisions, and each request
/// makes Blender prepare four levels.
pub const QUIET: Duration = Duration::from_secs(2);

/// An object LiveMesh streams now, as the app reports it each frame.
#[derive(Clone, Debug)]
pub struct Streamed {
    pub id: Uuid,
    pub name: String,
    pub digest: u64,
    pub rigged: bool,
    pub triangles: usize,
    /// When its digest last changed.
    pub since: Instant,
}

/// What the import window knows of LiveMesh.
#[derive(Default)]
pub struct Follow {
    pub streamed: Vec<Streamed>,
    /// The object whose levels Blender is preparing for the queue: its
    /// digest when asked, and whether a person asked (Add, or Import in the
    /// LiveMesh window) rather than the row following on its own.
    pub asking: Option<Ask>,
    /// Objects a person asked for, waiting for Blender to be free.
    pub wanted: Vec<Uuid>,
    /// The last request that failed, for each object (its digest then, and
    /// the error): not asked again on its own until it changes or Try again
    /// is pressed.
    pub failed: HashMap<Uuid, (u64, String)>,
    /// Objects whose levels came back and are being made into their row on
    /// a worker: not asked again on their own until that is done.
    pub applying: HashSet<Uuid>,
    /// The last snapshot revision reported, and the digests of the last
    /// few (`report_revision`): levels named by revision get the digest of
    /// the scene they were read from. Revisions count within one connection
    /// (`session`): a reconnected Blender may number them again from 1.
    pub session: u64,
    pub revision: Option<u64>,
    pub history: std::collections::VecDeque<(u64, Vec<(Uuid, u64)>)>,
    /// Levels read from a revision not reported yet, for each object: the
    /// row takes that revision's digest once it comes, nothing if it is
    /// skipped (`report_revision`).
    pub awaiting: HashMap<Uuid, Awaiting>,
    /// The connected add-on names the revision of every set of levels it
    /// sends (it lists `import-revision`): one that names none was not read
    /// from a captured scene, and is not taken as current.
    pub names_revisions: bool,
    /// Rows holding levels that named no revision (an older add-on, which
    /// cannot say what it read): the object's digest when they came. The
    /// row is not marked current (`LiveStatus::Unverified`), and is not
    /// asked again on its own until the object changes, so an add-on that
    /// can never confirm is not asked after every answer; Retry asks.
    pub unverified: HashMap<Uuid, u64>,
}

/// How many snapshot revisions `Follow::history` keeps.
const HISTORY: usize = 8;

/// How long levels naming a revision wait for that revision's snapshot
/// (`Awaiting`): the row is not asked of Blender again meanwhile.
const AWAIT_REVISION: Duration = Duration::from_secs(30);

/// Levels waiting for the digest of the revision they were read from.
#[derive(Clone, Copy, Debug)]
pub struct Awaiting {
    pub session: u64,
    pub revision: u64,
    /// Known once the revision is reported.
    pub digest: Option<u64>,
    pub at: Instant,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ask {
    pub source: Uuid,
    pub digest: u64,
    pub explicit: bool,
    /// When it was asked: Blender reads the scene when it handles the
    /// request, so an object that changed since may come back as another
    /// version than `digest` names.
    pub at: Instant,
}

/// Where a LiveMesh row stands, for the band at the top of its settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LiveStatus {
    /// The row holds what Blender shows.
    UpToDate,
    /// Changed in Blender: updated once the object is still.
    Waiting,
    /// Blender is preparing its new levels.
    Updating,
    /// Its price is being asked, the confirmation is open or it is being
    /// uploaded: it no longer changes.
    Held,
    /// Blender no longer sends the object (closed, disconnected): the row
    /// keeps its last levels.
    Gone,
    /// Follow Blender is off.
    Paused,
    /// Blender sent levels without saying which version of the object it
    /// read (an older add-on): perhaps not the latest. Asked again once the
    /// object changes, or with Retry.
    Unverified,
    Failed(String),
}
use crate::blender_live::protocol::{PreparedImage, PreparedSource};

fn entry(source: PreparedSource, images: Vec<PreparedImage>, prefs: &Preferences) -> Entry {
    let used: HashSet<_> = source.scene.materials.iter().flat_map(|m| m.images.into_iter().flatten()).collect();
    let images = images
        .into_iter()
        .enumerate()
        .filter(|(index, _)| used.contains(index))
        .map(|(index, image)| {
            (
                index,
                LocalImage {
                    path: None,
                    key: image.id,
                    empty_alpha: import_texture::empty_alpha(&image.pixels),
                    pixels: image.pixels,
                    asset: None,
                    name: format!("{} {}", source.name, index + 1),
                    from_group: false,
                    stored: None,
                },
            )
        })
        .collect();
    let mut draft = mesh::Draft::from_shared(source.scene, images);
    draft.lod_suffixes = prefs.mesh_suffixes.clone();
    draft.upload_timeout = prefs.mesh_upload_timeout;
    draft.options.textures = draft.scene.materials.iter().any(|m| m.images[0].is_some());
    // Keep the captured weights and bind matrices; joint-position overrides
    // remain off. This is the same rest mesh as the live attachment.
    if prefs.mesh_reliable_default {
        for lod in &mut draft.lods[..3] {
            lod.source = mesh::LodSource::Reliable;
        }
    }
    let id = source.id;
    let digest = source.digest;
    let mut entry = Entry::new(PathBuf::new(), Ok(Source::Mesh(Box::new(draft))), prefs.texture());
    entry.name = crate::text_validation::generated_name(&source.name, 63);
    entry.from_live = true;
    entry.live_source = Some(id);
    entry.live_digest = digest;
    entry
}

/// A row made from the demo's static LiveMesh object, with its streamed
/// source (for the tests of the window).
#[cfg(test)]
pub(crate) fn fixture_row() -> (Entry, crate::blender_live::protocol::PreparedSource) {
    let lib = crate::scene::avatar::AvatarLibrary::load();
    let prepared = crate::blender_live::demo_static_fixture(&lib.rig, false).expect("static object");
    let high = prepared.sources[0].clone();
    let lods = std::array::from_fn(|_| high.scene.clone());
    (entry_lods(high.clone(), prepared.images, &Preferences::default(), Some(lods)), high)
}

/// A LiveMesh row takes the levels Blender prepared again, and keeps what
/// was chosen in the window: the name, description and folder, the options
/// (size, textures, rigging, collision), and each level the person set
/// themselves (generated, or from a file) rather than left to Blender.
pub(super) fn follow(row: &mut Entry, mut updated: Entry, digest: u64, discarded: &mut Vec<Uuid>, jobs: &crate::scene::jobs::Jobs) {
    let (Some(Source::Mesh(old)), Some(Source::Mesh(new))) = (&mut row.source, &mut updated.source) else {
        return;
    };
    old.invalidate_quote();
    discarded.append(&mut old.discarded_quotes);
    new.options = old.options.clone();
    new.lod_suffixes.clone_from(&old.lod_suffixes);
    new.upload_timeout = old.upload_timeout;
    new.physics_file = old.physics_file.clone();
    new.physics_path.clone_from(&old.physics_path);
    new.physics_preset = old.physics_preset;
    // the files asked keep their order: a reply to an older request than
    // one already answered is still left (`Draft::takes_file`)
    new.file_asked = old.file_asked;
    new.file_done = old.file_done;
    for level in 0..3 {
        if !blender_level(&old.lods[level]) {
            let mut kept = old.lods[level].clone();
            // a level generated over Blender's (a Land impact fix keeps the
            // file under it for its Undo): that file is Blender's, and
            // follows it; a file the person loaded stays
            if kept.path.is_none() && kept.file.is_some() && blender_level(&new.lods[level]) {
                kept.file = new.lods[level].file.clone();
            }
            new.lods[level] = kept;
        }
    }
    new.previous_quote = old.previous_quote.take();
    new.auto_quote = old.auto_quote;
    new.fix_baseline = old.fix_baseline;
    new.priced_by_hand = old.priced_by_hand;
    new.preview_lod = old.preview_lod;
    new.preview_physics = old.preview_physics;
    new.show_textures = old.show_textures;
    new.explode = old.explode;
    new.preview_weights = old.preview_weights;
    new.preview_bend = old.preview_bend;
    new.show_joints = old.show_joints;
    new.show_overrides = old.show_overrides;
    new.clamp_scale();
    jobs.discard(row.source.take());
    row.source = updated.source.take();
    row.live_digest = digest;
    row.status = Status::Ready;
    row.preview = None;
    row.preview_generation += 1;
    row.preview_pending = false;
    row.preview_error = None;
    row.model = None;
}

/// A level Blender prepared (its "Blender" source in the levels card), not
/// one the person generated or loaded from a file.
fn blender_level(lod: &mesh::Lod) -> bool {
    lod.source == mesh::LodSource::File && lod.path.is_none() && lod.file.is_some()
}

impl Imports {
    /// What `report_streamed` takes from a LiveMesh snapshot: each object
    /// with the digest the window follows, which counts a change to its
    /// lower levels alone (`PreparedSource::import_digest`).
    pub fn streamed_of(snapshot: &crate::blender_live::protocol::Prepared) -> Vec<(Uuid, String, u64, bool, usize)> {
        snapshot
            .sources
            .iter()
            .map(|source| {
                let triangles = source.scene.models.iter().map(|model| model.triangles()).sum();
                (source.id, source.name.clone(), source.import_digest(), source.rigged(), triangles)
            })
            .collect()
    }

    /// Each frame, from the app: the objects LiveMesh streams (none when it
    /// is not connected).
    pub fn report_streamed(&mut self, sources: impl IntoIterator<Item = (Uuid, String, u64, bool, usize)>, now: Instant) {
        let old = std::mem::take(&mut self.live.streamed);
        self.live.streamed = sources
            .into_iter()
            .map(|(id, name, digest, rigged, triangles)| Streamed {
                since: old.iter().find(|s| s.id == id && s.digest == digest).map_or(now, |s| s.since),
                id,
                name,
                digest,
                rigged,
                triangles,
            })
            .collect();
    }

    /// Each frame, after `report_streamed`: the revision of the snapshot
    /// those objects came in. Levels Blender read from a revision not seen
    /// yet take its digest once it comes; a revision skipped (another sent
    /// over it) leaves them unknown, so the row asks again.
    pub fn report_revision(&mut self, session: u64, revision: u64, now: Instant) {
        // another connection: its revisions are not the last one's
        if self.live.session != session {
            self.live.session = session;
            self.live.revision = None;
            self.live.history.clear();
            self.live.awaiting.retain(|_, awaiting| awaiting.session == session);
        }
        if self.live.revision != Some(revision) {
            self.live.revision = Some(revision);
            let digests = self.live.streamed.iter().map(|s| (s.id, s.digest)).collect();
            self.live.history.push_back((revision, digests));
            while self.live.history.len() > HISTORY {
                self.live.history.pop_front();
            }
        }
        let history = &self.live.history;
        self.live.awaiting.retain(|source, awaiting| {
            if awaiting.digest.is_none() {
                match history.iter().find(|(r, _)| *r == awaiting.revision) {
                    Some((_, digests)) => match digests.iter().find(|(id, _)| id == source) {
                        Some((_, digest)) => awaiting.digest = Some(*digest),
                        None => return false,
                    },
                    None if revision > awaiting.revision => return false,
                    None => {}
                }
            }
            awaiting.session == session && now.saturating_duration_since(awaiting.at) < AWAIT_REVISION
        });
        let ready: Vec<(Uuid, u64)> = self
            .live
            .awaiting
            .iter()
            .filter(|(source, _)| !self.live.applying.contains(source))
            .filter_map(|(source, awaiting)| Some((*source, awaiting.digest?)))
            .collect();
        for (source, digest) in ready {
            if let Some(row) = self
                .entries
                .iter_mut()
                .find(|e| e.live_source == Some(source) && e.twin_of.is_none() && !matches!(e.status, Status::Done(_)))
            {
                row.live_digest = digest;
                self.live.awaiting.remove(&source);
            }
        }
    }

    /// The digest of the scene levels were read from, as Blender names it
    /// (`import-revision`, in connection `session`): known for a revision
    /// reported lately; to await for one not reported yet (kept only once
    /// the levels are taken); unknown (0) otherwise.
    fn digest_at(&self, source: Uuid, session: u64, revision: u64) -> (u64, Option<Awaiting>) {
        if session == self.live.session
            && let Some((_, digests)) = self.live.history.iter().find(|(r, _)| *r == revision)
        {
            return (digests.iter().find(|(id, _)| *id == source).map_or(0, |(_, digest)| *digest), None);
        }
        let later =
            session > self.live.session || (session == self.live.session && self.live.revision.is_none_or(|current| current < revision));
        let awaiting = later.then(|| Awaiting {
            session,
            revision,
            digest: None,
            at: Instant::now(),
        });
        (0, awaiting)
    }

    /// The row that holds this LiveMesh object, if one is in the queue and
    /// not uploaded yet.
    pub fn live_row(&self, source: Uuid) -> Option<&Entry> {
        self.entries
            .iter()
            .find(|e| e.live_source == Some(source) && e.twin_of.is_none() && !matches!(e.status, Status::Done(_)))
    }

    /// The streamed objects no row holds: listed dimmed, with Add.
    pub fn live_not_added(&self) -> impl Iterator<Item = &Streamed> {
        self.live.streamed.iter().filter(|s| self.live_row(s.id).is_none())
    }

    /// Whether a row no longer changes: its price is being asked, the price
    /// confirmation is open, or it is being uploaded.
    pub fn live_held(&self, entry: &Entry) -> bool {
        self.confirm
            || self.busy()
            || !matches!(entry.status, Status::Ready)
            || matches!(&entry.source, Some(Source::Mesh(draft)) if draft.pending.is_some())
    }

    /// Add, or Import in the LiveMesh window: the object's levels are asked
    /// of Blender as soon as it is free.
    pub fn want_live(&mut self, source: Uuid) {
        self.live.failed.remove(&source);
        if !self.live.wanted.contains(&source) && self.live.asking.is_none_or(|ask| ask.source != source) {
            self.live.wanted.push(source);
        }
    }

    /// The next object to ask Blender for, once it is free: one a person
    /// asked for first, then a followed row whose object changed and has
    /// been still for `QUIET`.
    pub fn next_live_ask(&mut self, now: Instant) -> Option<Uuid> {
        if self.live.asking.is_some() {
            return None;
        }
        let digest = |source| self.live.streamed.iter().find(|s| s.id == source).map(|s| s.digest);
        // one still being built into its row waits: an older answer must
        // not land after a newer one
        if let Some(at) = self.live.wanted.iter().position(|source| !self.live.applying.contains(source)) {
            let source = self.live.wanted.remove(at);
            self.live.asking = Some(Ask {
                source,
                digest: digest(source).unwrap_or_default(),
                explicit: true,
                at: now,
            });
            return Some(source);
        }
        let ask = self.live.streamed.iter().find_map(|streamed| {
            let row = self.live_row(streamed.id)?;
            let failed = self
                .live
                .failed
                .get(&streamed.id)
                .is_some_and(|(digest, _)| *digest == streamed.digest)
                || self.live.unverified.get(&streamed.id) == Some(&streamed.digest);
            // levels taken, their revision's snapshot not reported yet: not
            // asked again before it comes (or its 30 s wait ends)
            let awaited = self
                .live
                .awaiting
                .get(&streamed.id)
                .is_some_and(|awaiting| now.saturating_duration_since(awaiting.at) < AWAIT_REVISION);
            (row.live_follow
                && !self.live.applying.contains(&streamed.id)
                && streamed.digest != row.live_digest
                && now.duration_since(streamed.since) >= QUIET
                && !failed
                && !awaited
                && !self.live_held(row))
            .then_some(Ask {
                source: streamed.id,
                digest: streamed.digest,
                explicit: false,
                at: now,
            })
        })?;
        // a new attempt: the last one's error goes
        self.live.failed.remove(&ask.source);
        self.live.asking = Some(ask);
        Some(ask.source)
    }

    /// Blender could not prepare the levels asked for.
    pub fn live_ask_failed(&mut self, message: String) {
        if let Some(ask) = self.live.asking.take() {
            self.live.failed.insert(ask.source, (ask.digest, message));
        }
    }

    /// Levels Blender prepared. A row that holds the object takes them, if it
    /// still follows and is not held; otherwise a new row is added. The levels
    /// come back when the window cannot take a new row yet.
    pub fn receive_live(
        &mut self,
        bundle: crate::blender_live::import::Bundle,
        jobs: &crate::scene::jobs::Jobs,
        ctx: &egui::Context,
    ) -> Option<crate::blender_live::import::Bundle> {
        let source = bundle.high.id;
        let ask = self.live.asking.filter(|ask| ask.source == source);
        // newer levels: an older wait is over
        self.live.awaiting.remove(&source);
        self.live.unverified.remove(&source);
        let streamed = self.live.streamed.iter().find(|s| s.id == source).map(|s| (s.digest, s.since));
        // what the levels were read from: a digest, a revision still to be
        // reported, or nothing known (`Follow::unverified`)
        let (digest, awaiting, unverified) = match (bundle.revision, ask) {
            // Blender names the snapshot of the scene it read
            (Some(revision), _) => {
                let (digest, awaiting) = self.digest_at(source, bundle.session, revision);
                (digest, awaiting, None)
            }
            // an older add-on, the object changed after it was asked for:
            // asked again once more, for the version it has now
            (None, Some(ask)) if !self.live.names_revisions && streamed.is_some_and(|(_, since)| since > ask.at) => (0, None, None),
            // levels that name no version: never marked current, and not
            // asked again until the object changes
            (None, _) => (0, None, Some(streamed.map(|(digest, _)| digest).unwrap_or_default())),
        };
        let explicit = ask.is_none_or(|ask| ask.explicit);
        if let Some(row) = self.live_row(source) {
            // a row being priced or paid for keeps what was priced; it asks
            // again once free, since its digest is still the old one
            let take = !self.live_held(row) && (row.live_follow || explicit);
            let id = row.id;
            self.live.asking = None;
            if !take {
                return None;
            }
            // the levels are taken: their revision's digest is awaited
            if let Some(awaiting) = awaiting {
                self.live.awaiting.insert(source, awaiting);
            }
            if let Some(at) = unverified {
                self.live.unverified.insert(source, at);
            }
            // Import in the LiveMesh window (or Add): the window comes forward
            // on the row it updated
            if explicit {
                self.active = Some(id);
                self.show_window(ctx);
            }
            // asked of Blender no more until the row has them
            self.live.applying.insert(source);
            let prefs = self.load_preferences.clone();
            let tx = self.tx.clone();
            let wake = ctx.clone();
            jobs.execute(move || {
                let updated = entry_lods(bundle.high, bundle.images, &prefs, Some(bundle.lods));
                let _ = tx.send(Worker::LiveUpdated(id, source, Box::new(updated), digest, explicit));
                wake.request_repaint();
            });
            return None;
        }
        // an automatic refresh asked for a row that is gone (removed, the
        // queue cleared): nothing to update, and no row is made from it; a
        // new row comes only from Add or Import
        if ask.is_some_and(|ask| !ask.explicit) {
            self.live.asking = None;
            return None;
        }
        // a new row waits while the paid confirmation is open: adding it
        // would change the selection the person is about to pay for
        if self.pending_files.is_some() || self.confirm || self.busy() || self.entries.len() >= 512 {
            return Some(bundle);
        }
        self.live.asking = None;
        if let Some(awaiting) = awaiting {
            self.live.awaiting.insert(source, awaiting);
        }
        self.open_live_mesh_lods(bundle.high, bundle.images, Some(bundle.lods), digest, jobs, ctx);
        self.show_window(ctx);
        None
    }

    /// The import window open, in front, even reduced to its title bar.
    fn show_window(&mut self, ctx: &egui::Context) {
        self.open = true;
        crate::ui::widgets::bring_floater_front(ctx, ui::WINDOW);
    }

    /// Where a LiveMesh row stands; `None` for any other row.
    pub fn live_status(&self, id: Uuid) -> Option<LiveStatus> {
        let row = self.entries.iter().find(|e| e.id == id)?;
        let source = row.live_source?;
        let streamed = self.live.streamed.iter().find(|s| s.id == source);
        Some(if !row.live_follow {
            LiveStatus::Paused
        } else if self.live_held(row) {
            LiveStatus::Held
        } else if self.live.asking.is_some_and(|ask| ask.source == source) || self.live.applying.contains(&source) {
            LiveStatus::Updating
        } else if let Some((digest, message)) = self.live.failed.get(&source)
            && streamed.is_none_or(|s| s.digest == *digest)
        {
            LiveStatus::Failed(message.clone())
        } else if row.live_digest == 0
            && let Some(s) = streamed
            && self.live.unverified.get(&source) == Some(&s.digest)
        {
            LiveStatus::Unverified
        } else {
            match streamed {
                None => LiveStatus::Gone,
                Some(s) if s.digest != row.live_digest => LiveStatus::Waiting,
                Some(_) => LiveStatus::UpToDate,
            }
        })
    }
}

impl Imports {
    pub fn open_live_mesh(
        &mut self,
        source: PreparedSource,
        images: Vec<PreparedImage>,
        jobs: &crate::scene::jobs::Jobs,
        ctx: &egui::Context,
    ) {
        let digest = source.digest;
        self.open_live_mesh_lods(source, images, None, digest, jobs, ctx);
    }

    fn open_live_mesh_lods(
        &mut self,
        source: PreparedSource,
        images: Vec<PreparedImage>,
        lods: Option<[Arc<aurora_assets::import_mesh::Scene>; 3]>,
        digest: u64,
        jobs: &crate::scene::jobs::Jobs,
        ctx: &egui::Context,
    ) {
        if self.pending_files.is_some() || self.busy() {
            return;
        }
        let request = Uuid::new_v4();
        let id = Uuid::new_v4();
        self.pending_files = Some(request);
        self.open(Choice::Mesh);
        self.active = Some(id);
        for entry in &mut self.entries {
            entry.selected = false;
        }
        let prefs = self.load_preferences.clone();
        let tx = self.tx.clone();
        let wake = ctx.clone();
        jobs.execute(move || {
            let mut entry = entry_lods(source, images, &prefs, lods);
            entry.id = id;
            entry.live_digest = digest;
            let _ = tx.send(Worker::Loaded(request, vec![entry]));
            wake.request_repaint();
        });
    }
}

fn entry_lods(
    source: PreparedSource,
    images: Vec<PreparedImage>,
    prefs: &Preferences,
    lods: Option<[Arc<aurora_assets::import_mesh::Scene>; 3]>,
) -> Entry {
    let mut entry = entry(source, images, prefs);
    if let Some(lods) = lods
        && let Some(Source::Mesh(draft)) = &mut entry.source
    {
        for (level, scene) in lods.into_iter().enumerate() {
            draft.lods[level].triangles = scene.models.iter().map(|model| model.triangles()).sum();
            draft.lods[level].source = mesh::LodSource::File;
            draft.lods[level].file = Some(scene);
        }
    }
    entry
}

#[cfg(test)]
mod tests {
    /// A refresh keeps the order of the files asked: a lower level's file A,
    /// then B answered first, then A's late reply, which is left.
    #[test]
    fn a_refresh_keeps_the_order_of_the_files_asked() {
        let (mut row, _) = fixture_row();
        let (updated, _) = fixture_row();
        let Some(Source::Mesh(draft)) = &mut row.source else {
            panic!("mesh row")
        };
        draft.file_asked[1] = 2;
        assert!(draft.takes_file(1, 2), "B");
        let (jobs, _results) = crate::scene::jobs::Jobs::new();
        follow(&mut row, updated, 7, &mut Vec::new(), &jobs);
        let Some(Source::Mesh(draft)) = &mut row.source else {
            panic!("mesh row")
        };
        assert!(!draft.takes_file(1, 1), "A, asked before B, is left");
        assert!(draft.takes_file(1, 3), "a file asked since is taken");
    }

    use super::*;

    fn static_bundle() -> (crate::blender_live::protocol::PreparedSource, crate::blender_live::import::Bundle) {
        let lib = crate::scene::avatar::AvatarLibrary::load();
        let prepared = crate::blender_live::demo_static_fixture(&lib.rig, false).expect("static object");
        let high = prepared.sources[0].clone();
        let bundle = crate::blender_live::import::Bundle {
            lods: std::array::from_fn(|_| high.scene.clone()),
            high: high.clone(),
            images: prepared.images,
            revision: None,
            session: 0,
        };
        (high, bundle)
    }

    fn row_from(bundle: &crate::blender_live::import::Bundle) -> Entry {
        entry_lods(
            bundle.high.clone(),
            bundle.images.clone(),
            &Preferences::default(),
            Some(bundle.lods.clone()),
        )
    }

    #[test]
    fn a_live_row_asks_again_once_its_object_is_still_and_never_while_held() {
        let (source, bundle) = static_bundle();
        let mut imports = Imports::default();
        let row = row_from(&bundle);
        let id = row.id;
        assert_eq!((row.live_source, row.live_digest), (Some(source.id), source.digest));
        imports.entries.push(row);
        let start = Instant::now();
        let stream = |imports: &mut Imports, digest: u64, at: Instant| {
            imports.report_streamed([(source.id, source.name.clone(), digest, false, 12)], at);
        };
        stream(&mut imports, source.digest, start);
        assert_eq!(imports.live_status(id), Some(LiveStatus::UpToDate));
        assert_eq!(imports.live_not_added().count(), 0, "its row holds it");
        assert_eq!(imports.next_live_ask(start + QUIET * 3), None, "nothing changed");
        // changed in Blender: asked once the object has been still for QUIET
        let changed = start + Duration::from_secs(1);
        stream(&mut imports, source.digest + 1, changed);
        stream(&mut imports, source.digest + 1, changed + Duration::from_millis(500));
        assert_eq!(imports.live_status(id), Some(LiveStatus::Waiting));
        assert_eq!(imports.next_live_ask(changed + QUIET / 2), None, "still moving");
        // the confirmation is open: the snapshot, nothing asked
        imports.confirm = true;
        assert_eq!(imports.live_status(id), Some(LiveStatus::Held));
        assert_eq!(imports.next_live_ask(changed + QUIET * 3), None);
        imports.confirm = false;
        // its price being asked holds it too
        if let Some(Source::Mesh(draft)) = &mut imports.entries[0].source {
            draft.pending = Some(Uuid::new_v4());
        }
        assert_eq!(imports.next_live_ask(changed + QUIET * 3), None);
        if let Some(Source::Mesh(draft)) = &mut imports.entries[0].source {
            draft.pending = None;
        }
        // Follow Blender off
        imports.entries[0].live_follow = false;
        assert_eq!(imports.live_status(id), Some(LiveStatus::Paused));
        assert_eq!(imports.next_live_ask(changed + QUIET * 3), None);
        imports.entries[0].live_follow = true;
        assert_eq!(imports.next_live_ask(changed + QUIET), Some(source.id));
        assert_eq!(imports.live_status(id), Some(LiveStatus::Updating));
        assert_eq!(
            imports.live.asking,
            Some(Ask {
                source: source.id,
                digest: source.digest + 1,
                explicit: false,
                at: changed + QUIET,
            })
        );
        assert_eq!(imports.next_live_ask(changed + QUIET * 3), None, "one request at a time");
        // refused: not asked again until the object changes again
        imports.live_ask_failed("busy".into());
        assert_eq!(imports.live_status(id), Some(LiveStatus::Failed("busy".into())));
        assert_eq!(imports.next_live_ask(changed + QUIET * 3), None);
        let again = changed + QUIET * 4;
        stream(&mut imports, source.digest + 2, again);
        assert_eq!(imports.next_live_ask(again + QUIET), Some(source.id));
        // gone from Blender: the row keeps its levels
        imports.live.asking = None;
        imports.report_streamed([], again + QUIET);
        assert_eq!(imports.live_status(id), Some(LiveStatus::Gone));
    }

    /// Levels Blender names by the snapshot revision of the scene it read
    /// (`import-revision`): a revision seen gives its digest at once; one
    /// not seen yet gives its digest once it comes; one never streamed
    /// (another sent over it) leaves the row unknown, so it asks again.
    #[test]
    fn levels_named_by_revision_take_the_digest_of_the_scene_read() {
        let _inline = crate::scene::jobs::execute_inline_on_this_thread();
        let ctx = egui::Context::default();
        let (jobs, _results) = crate::scene::jobs::Jobs::new();
        let world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let (source, bundle) = static_bundle();
        let mut imports = Imports::default();
        imports.entries.push(row_from(&bundle));
        let start = Instant::now();
        let (a, b) = (source.digest + 10, source.digest + 20);
        let stream = |imports: &mut Imports, digest: u64, revision: u64, at: Instant| {
            imports.report_streamed([(source.id, source.name.clone(), digest, false, 12)], at);
            imports.report_revision(0, revision, at);
        };
        let levels = |imports: &mut Imports, revision: u64| {
            let mut bundle = static_bundle().1;
            bundle.revision = Some(revision);
            assert!(imports.receive_live(bundle, &jobs, &ctx).is_none());
            imports.poll(&ctx, &jobs, &world, &Default::default());
        };
        stream(&mut imports, a, 5, start);
        // read from A, revision 5, already seen
        levels(&mut imports, 5);
        assert_eq!(imports.entries[0].live_digest, a);
        // read from B, captured as revision 6 but never streamed: the object
        // went back to A, sent as revision 7
        levels(&mut imports, 6);
        stream(&mut imports, a, 7, start + QUIET);
        assert_ne!(imports.entries[0].live_digest, a, "B's levels are not A's");
        assert_eq!(imports.next_live_ask(start + QUIET * 3), Some(source.id), "asked again");
        imports.live.asking = None;
        // read from B, revision 8, which comes after the levels
        levels(&mut imports, 8);
        assert_eq!(imports.entries[0].live_digest, 0, "not known yet");
        // not asked again while its revision is awaited, but once that wait
        // ends (a snapshot the viewer never took)
        assert_eq!(imports.next_live_ask(start + QUIET * 4), None, "its revision awaited");
        assert_eq!(imports.next_live_ask(start + AWAIT_REVISION + QUIET * 4), Some(source.id));
        imports.live.asking = None;
        stream(&mut imports, b, 8, start + QUIET * 4);
        assert_eq!(imports.entries[0].live_digest, b);
        assert_eq!(imports.live_status(imports.entries[0].id), Some(LiveStatus::UpToDate));
    }

    /// The rest of `import-revision`: levels the row leaves (held by the
    /// confirmation) await nothing; Blender reconnected numbers revisions
    /// again, and the last connection's are not taken for them; an add-on
    /// that names revisions and sends levels naming none is not current.
    #[test]
    fn named_levels_follow_their_row_and_their_connection() {
        let _inline = crate::scene::jobs::execute_inline_on_this_thread();
        let ctx = egui::Context::default();
        let (jobs, _results) = crate::scene::jobs::Jobs::new();
        let world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let (source, bundle) = static_bundle();
        let mut imports = Imports::default();
        imports.entries.push(row_from(&bundle));
        let start = Instant::now();
        let (a, b) = (source.digest + 10, source.digest + 20);
        let stream = |imports: &mut Imports, session: u64, digest: u64, revision: u64| {
            imports.report_streamed([(source.id, source.name.clone(), digest, false, 12)], start);
            imports.report_revision(session, revision, start);
        };
        let levels = |imports: &mut Imports, session: u64, revision: Option<u64>| {
            let mut bundle = static_bundle().1;
            (bundle.session, bundle.revision) = (session, revision);
            assert!(imports.receive_live(bundle, &jobs, &ctx).is_none());
            imports.poll(&ctx, &jobs, &world, &Default::default());
        };
        stream(&mut imports, 1, a, 3);
        levels(&mut imports, 1, Some(3));
        assert_eq!(imports.entries[0].live_digest, a);
        // B's levels come while the confirmation is open: left, and their
        // revision, coming after, gives the row nothing
        imports.confirm = true;
        levels(&mut imports, 1, Some(4));
        assert!(imports.live.awaiting.is_empty(), "nothing awaited for levels left");
        stream(&mut imports, 1, b, 4);
        imports.confirm = false;
        assert_eq!(imports.entries[0].live_digest, a, "still A's levels");
        assert_eq!(imports.live_status(imports.entries[0].id), Some(LiveStatus::Waiting));
        // Blender restarted: revision 3 again, now B
        stream(&mut imports, 2, b, 3);
        levels(&mut imports, 2, Some(3));
        assert_eq!(imports.entries[0].live_digest, b, "the new connection's revision 3");
        // levels of the last connection, late: not this one's revision 3
        stream(&mut imports, 2, a, 4);
        levels(&mut imports, 1, Some(3));
        assert_eq!(imports.entries[0].live_digest, 0);
        // levels naming no revision from an add-on that names them
        imports.live.names_revisions = true;
        levels(&mut imports, 2, None);
        assert_eq!(imports.entries[0].live_digest, 0, "not marked current");
        // from an older add-on, which names none: perhaps B's, read while
        // Blender went from A to B and back before reporting B; never
        // marked current, and not asked again after every answer
        imports.live.names_revisions = false;
        imports.live.asking = Some(Ask {
            source: source.id,
            digest: a,
            explicit: false,
            at: start,
        });
        levels(&mut imports, 2, None);
        assert_eq!(imports.entries[0].live_digest, 0, "not marked current");
        let id = imports.entries[0].id;
        assert_eq!(imports.live_status(id), Some(LiveStatus::Unverified));
        assert_eq!(imports.next_live_ask(start + QUIET * 4), None, "not asked again on its own");
        // Try again asks
        imports.want_live(source.id);
        assert_eq!(imports.next_live_ask(start + QUIET * 4), Some(source.id));
        imports.live.asking = None;
        // the object changes: asked again
        let reported = start + QUIET;
        imports.report_streamed([(source.id, source.name.clone(), b, false, 12)], reported);
        assert_eq!(imports.live_status(id), Some(LiveStatus::Waiting));
        assert_eq!(imports.next_live_ask(reported + QUIET), Some(source.id));
    }

    /// Levels a person asked for reach a row that does not follow on its
    /// own; levels being made into a row are not asked again meanwhile;
    /// each object keeps its own failure.
    #[test]
    fn asked_levels_reach_a_paused_row_and_an_object_is_prepared_once() {
        let _inline = crate::scene::jobs::execute_inline_on_this_thread();
        let ctx = egui::Context::default();
        let (jobs, _results) = crate::scene::jobs::Jobs::new();
        let world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let (source, bundle) = static_bundle();
        let mut imports = Imports::default();
        let mut row = row_from(&bundle);
        row.live_follow = false;
        imports.entries.push(row);
        let start = Instant::now();
        imports.report_streamed([(source.id, source.name.clone(), source.digest + 1, false, 12)], start);
        // Import in the LiveMesh window, with Get updates off
        imports.want_live(source.id);
        assert_eq!(imports.next_live_ask(start), Some(source.id));
        assert!(imports.receive_live(static_bundle().1, &jobs, &ctx).is_none());
        imports.poll(&ctx, &jobs, &world, &Default::default());
        // an older add-on's levels, naming no version: taken, held unverified
        assert_eq!(imports.entries[0].live_digest, 0, "the row took them, not marked current");
        assert_eq!(imports.live.unverified.get(&source.id), Some(&(source.digest + 1)));
        // following: once the levels are back, nothing is asked again
        // before the row has them
        imports.entries[0].live_follow = true;
        let later = start + QUIET * 4;
        imports.report_streamed([(source.id, source.name.clone(), source.digest + 2, false, 12)], later);
        assert_eq!(imports.next_live_ask(later + QUIET), Some(source.id));
        assert!(imports.receive_live(static_bundle().1, &jobs, &ctx).is_none());
        assert_eq!(imports.live_status(imports.entries[0].id), Some(LiveStatus::Updating));
        assert_eq!(imports.next_live_ask(later + QUIET * 2), None, "one preparation");
        imports.poll(&ctx, &jobs, &world, &Default::default());
        assert!(imports.live.applying.is_empty());
        assert_eq!(imports.live.unverified.get(&source.id), Some(&(source.digest + 2)));
        assert_eq!(imports.live_status(imports.entries[0].id), Some(LiveStatus::Unverified));
        // the object changes after it is asked for, and back: what Blender
        // prepared is not known, so the row asks again once still
        let asked = later + QUIET * 4;
        imports.report_streamed([(source.id, source.name.clone(), source.digest + 3, false, 12)], asked - QUIET * 2);
        assert_eq!(imports.next_live_ask(asked), Some(source.id));
        imports.report_streamed([(source.id, source.name.clone(), source.digest + 4, false, 12)], asked + QUIET / 4);
        imports.report_streamed([(source.id, source.name.clone(), source.digest + 3, false, 12)], asked + QUIET / 2);
        assert!(imports.receive_live(static_bundle().1, &jobs, &ctx).is_none());
        imports.poll(&ctx, &jobs, &world, &Default::default());
        assert_ne!(imports.entries[0].live_digest, source.digest + 3, "not marked current");
        assert_eq!(imports.next_live_ask(asked + QUIET * 2), Some(source.id), "asked again");
        imports.live.asking = None;
        // two objects failing keep their own failures
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        for (object, message) in [(a, "a"), (b, "b")] {
            imports.live.asking = Some(Ask {
                source: object,
                digest: 1,
                explicit: false,
                at: Instant::now(),
            });
            imports.live_ask_failed(message.into());
        }
        assert_eq!(imports.live.failed.get(&a), Some(&(1, "a".to_owned())));
        assert_eq!(imports.live.failed.get(&b), Some(&(1, "b".to_owned())));
    }

    #[test]
    fn a_person_asking_comes_first_and_a_streamed_object_without_a_row_is_offered() {
        let (source, _) = static_bundle();
        let mut imports = Imports::default();
        let now = Instant::now();
        imports.report_streamed([(source.id, source.name.clone(), source.digest, false, 12)], now);
        assert_eq!(imports.live_not_added().map(|s| s.id).collect::<Vec<_>>(), vec![source.id]);
        imports.want_live(source.id);
        imports.want_live(source.id);
        assert_eq!(imports.live.wanted, vec![source.id], "asked once");
        assert_eq!(imports.next_live_ask(now), Some(source.id), "no wait for a press");
        assert!(imports.live.asking.is_some_and(|ask| ask.explicit && ask.digest == source.digest));
    }

    #[test]
    fn new_levels_keep_the_window_settings_and_a_held_row_drops_them() {
        let (jobs, _results) = crate::scene::jobs::Jobs::new();
        let (source, bundle) = static_bundle();
        let mut row = row_from(&bundle);
        row.name = "My chair".into();
        if let Some(Source::Mesh(draft)) = &mut row.source {
            draft.options.scale = 0.5;
            draft.options.physics_source = 2;
            // Medium generated by the person, not left to Blender
            draft.lods[1].source = mesh::LodSource::Legacy;
            draft.lods[1].file = None;
            draft.lods[1].triangles = 7;
        }
        let mut updated = row_from(&bundle);
        if let Some(Source::Mesh(draft)) = &mut updated.source {
            draft.lods[0].triangles = 4242;
            draft.lods[1].triangles = 4343;
        }
        let generation = row.preview_generation;
        follow(&mut row, updated, 77, &mut Vec::new(), &jobs);
        let Some(Source::Mesh(draft)) = &row.source else { panic!("mesh") };
        assert_eq!(row.name, "My chair");
        assert_eq!((draft.options.scale, draft.options.physics_source), (0.5, 2));
        assert_eq!(draft.lods[0].triangles, 4242, "Blender's level taken again");
        assert!(
            draft.lods[1].source == mesh::LodSource::Legacy && draft.lods[1].triangles == 7,
            "the person's level kept"
        );
        assert_eq!(row.live_digest, 77);
        assert_eq!(row.preview_generation, generation + 1, "a new preview");
        assert!(draft.quote.is_none() && draft.prepared.is_none(), "priced again");
        // levels arriving while the confirmation is open are dropped
        let ctx = egui::Context::default();
        let mut imports = Imports::default();
        let id = row.id;
        imports.entries.push(row);
        imports.confirm = true;
        imports.live.asking = Some(Ask {
            source: source.id,
            digest: 99,
            explicit: false,
            at: Instant::now(),
        });
        assert!(imports.receive_live(static_bundle().1, &jobs, &ctx).is_none());
        assert!(imports.live.asking.is_none());
        imports.confirm = false;
        assert!(
            imports.rx.recv_timeout(Duration::from_millis(200)).is_err(),
            "nothing prepared for a held row"
        );
        // free again: the row takes them
        assert!(imports.receive_live(static_bundle().1, &jobs, &ctx).is_none());
        assert!(matches!(
            imports.rx.recv_timeout(Duration::from_secs(10)),
            Ok(Worker::LiveUpdated(row, ..)) if row == id
        ));
        // an object no row holds: a new row is on its way
        imports.entries.clear();
        assert!(imports.receive_live(static_bundle().1, &jobs, &ctx).is_none());
        assert!(imports.pending_files.is_some());
    }
    /// A level a fix generated over Blender's keeps Blender's newest file
    /// under it, for its Undo; a file the person loaded stays.
    #[test]
    fn a_fixed_level_keeps_blender_s_newest_file_under_it() {
        let (jobs, _results) = crate::scene::jobs::Jobs::new();
        let (_, bundle) = static_bundle();
        let mut row = row_from(&bundle);
        let theirs = std::path::PathBuf::from("mine_lod2.dae");
        if let Some(Source::Mesh(draft)) = &mut row.source {
            // a Land impact fix: Legacy over Blender's file
            draft.lods[1].source = mesh::LodSource::Legacy;
            // a file the person loaded, then generated over
            draft.lods[2].source = mesh::LodSource::Legacy;
            draft.lods[2].path = Some(theirs.clone());
        }
        let old_file = match &row.source {
            Some(Source::Mesh(draft)) => draft.lods[2].file.clone().expect("a file"),
            _ => panic!("mesh"),
        };
        let mut updated = row_from(&bundle);
        let newest = std::sync::Arc::new((*bundle.lods[1]).clone());
        if let Some(Source::Mesh(draft)) = &mut updated.source {
            draft.lods[1].file = Some(newest.clone());
            draft.lods[2].file = Some(std::sync::Arc::new((*bundle.lods[2]).clone()));
        }
        follow(&mut row, updated, 5, &mut Vec::new(), &jobs);
        let Some(Source::Mesh(draft)) = &row.source else { panic!("mesh") };
        assert_eq!(draft.lods[1].source, mesh::LodSource::Legacy, "the fix kept");
        assert!(
            std::sync::Arc::ptr_eq(draft.lods[1].file.as_ref().expect("file"), &newest),
            "Blender's newest under it"
        );
        assert!(
            std::sync::Arc::ptr_eq(draft.lods[2].file.as_ref().expect("file"), &old_file),
            "the person's file stays"
        );
        assert_eq!(draft.lods[2].path.as_ref(), Some(&theirs));
    }

    /// An object asked for again while its last answer is still being built
    /// into its row waits for it: an older answer never lands after a newer.
    #[test]
    fn an_explicit_ask_waits_for_its_row_to_be_built() {
        let mut imports = Imports::default();
        let source = Uuid::new_v4();
        imports.live.applying.insert(source);
        imports.want_live(source);
        assert_eq!(imports.next_live_ask(Instant::now()), None);
        imports.live.applying.remove(&source);
        assert_eq!(imports.next_live_ask(Instant::now()), Some(source));
    }
    use base64::{Engine, engine::general_purpose::STANDARD};
    use glam::Mat4;

    #[test]
    fn blender_lods_are_assigned_to_file_levels_and_remain_unquoted() {
        let lib = crate::scene::avatar::AvatarLibrary::load();
        let prepared = crate::blender_live::demo_fixture(&lib.rig, false).expect("live input");
        let high = prepared.sources[0].clone();
        let lods = std::array::from_fn(|_| high.scene.clone());
        let entry = entry_lods(high, prepared.images, &Preferences::default(), Some(lods));
        let Some(Source::Mesh(draft)) = &entry.source else {
            panic!("mesh draft")
        };
        assert!(
            draft.lods[..3]
                .iter()
                .all(|lod| lod.source == mesh::LodSource::File && lod.file.is_some() && lod.path.is_none())
        );
        let prepared = mesh::prepare(draft).expect("prepared levels");
        assert!(prepared.lods.iter().all(|lods| lods.iter().all(Option::is_some)));
        assert!(draft.quote.is_none() && draft.pending.is_none());
    }

    #[test]
    fn blender_live_upload_freezes_all_parts_skin_materials_and_pixels_into_an_unquoted_draft() {
        let vertices: Vec<_> = [[0.0, 0.0, 0.0], [0.4, 0.0, 0.0], [0.0, 0.4, 0.4]]
            .into_iter()
            .map(|position| serde_json::json!({"position":position,"normal":[0,0,1],"uv":[0,0],"joints":[0,0,0,0],"weights":[1,0,0,0]}))
            .collect();
        let face = serde_json::json!({"color":[0.3,0.5,0.8,1],"vertices":vertices,"indices":[0,1,2],
            "material":{"metallic":0.7,"roughness":0.2,"emissive":[0,0,0],"double_sided":false,
                "alpha_mode":"OPAQUE","textures":[0,null,null,null]}});
        let mut wire = serde_json::json!({"protocol":1,"revision":1,"images":[{"width":2,"height":2,"rgba":STANDARD.encode([255;16])}],
            "meshes":[{"name":"Frozen shirt","joints":["mPelvis"],"inverse_bind":[Mat4::IDENTITY.to_cols_array()],"faces":vec![face;9]}]});
        let decode = |wire: &serde_json::Value| {
            crate::blender_live::protocol::prepare(&serde_json::to_vec(wire).expect("JSON"), &HashSet::from(["mPelvis".into()]))
                .expect("valid capture")
        };
        let first = decode(&wire);
        let frozen_scene = first.sources[0].scene.clone();
        let entry = entry(first.sources[0].clone(), first.images, &Preferences::default());
        let Some(Source::Mesh(draft)) = &entry.source else {
            panic!("mesh draft");
        };
        assert!(entry.from_live && entry.path.as_os_str().is_empty());
        assert!(entry.selected && matches!(entry.status, Status::Ready));
        assert!(draft.quote.is_none() && draft.pending.is_none());
        assert!(draft.options.skin && draft.options.textures && !draft.options.joints);
        assert!(Arc::ptr_eq(&draft.scene, &frozen_scene));
        assert_eq!(draft.scene.materials[0].value.metallic_factor, 0.7);
        assert_eq!(draft.images[&0].pixels.data, [255; 16]);
        wire["revision"] = 2.into();
        wire["images"][0]["rgba"] = STANDARD.encode([128; 16]).into();
        wire["meshes"][0]["faces"][0]["vertices"][0]["position"] = serde_json::json!([1, 0, 0]);
        let latest = decode(&wire);
        assert_ne!(latest.sources[0].scene.models[0].center, draft.scene.models[0].center);
        assert_eq!(
            draft.images[&0].pixels.data, [255; 16],
            "live painting cannot alter a pending draft"
        );
        let prepared = mesh::prepare(draft).expect("prepare all parts");
        let request = mesh::request(
            draft,
            &prepared,
            Uuid::from_u128(1),
            Uuid::from_u128(2),
            &entry.name,
            "",
            Permissions::default(),
            entry.options,
        )
        .expect("ordinary upload resources");
        let query = aurora_llsd::from_xml(&request.query).expect("fee query");
        let resources = aurora_llsd::from_xml(&request.resources).expect("resources");
        assert_eq!(resources["mesh_list"].as_array().len(), 2);
        assert_eq!(resources["instance_list"].as_array().len(), 2);
        assert_eq!(
            resources["texture_list"].as_array().len(),
            1,
            "diffuse texture deduplicated across all faces/parts"
        );
        assert_eq!(query["asset_resources"]["instance_list"], resources["instance_list"]);
        for model in &draft.scene.models {
            assert_eq!(model.skin.as_ref().expect("skin").names, ["mPelvis"]);
        }
    }

    /// An automatic refresh in flight for a row removed meanwhile makes no
    /// row; an Add waits while the paid confirmation is open, so the rows
    /// being paid for stay selected, then comes in.
    #[test]
    fn a_refresh_for_a_removed_row_makes_none_and_an_add_waits_for_the_confirmation() {
        let _inline = crate::scene::jobs::execute_inline_on_this_thread();
        let ctx = egui::Context::default();
        let (jobs, _results) = crate::scene::jobs::Jobs::new();
        let (source, bundle) = static_bundle();
        let mut imports = Imports::default();
        imports.entries.push(row_from(&bundle));
        let start = Instant::now();
        imports.report_streamed([(source.id, source.name.clone(), source.digest + 1, false, 12)], start);
        let later = start + QUIET * 4;
        assert_eq!(imports.next_live_ask(later), Some(source.id), "an automatic refresh");
        assert!(imports.live.asking.is_some_and(|ask| !ask.explicit));
        imports.entries.clear();
        assert!(imports.receive_live(static_bundle().1, &jobs, &ctx).is_none());
        assert!(imports.entries.is_empty(), "the removed row is not made again");
        assert!(imports.live.asking.is_none());
        // Add, while a payment is being confirmed
        let mut priced = row_from(&bundle);
        priced.live_source = None;
        priced.selected = true;
        imports.entries.push(priced);
        imports.confirm = true;
        imports.want_live(source.id);
        let ask = later + QUIET * 4;
        assert_eq!(imports.next_live_ask(ask), Some(source.id));
        let waiting = imports.receive_live(static_bundle().1, &jobs, &ctx);
        assert!(waiting.is_some(), "held while the confirmation is open");
        assert_eq!(imports.entries.len(), 1);
        assert!(imports.entries[0].selected, "the row being paid for stays selected");
        imports.confirm = false;
        assert!(imports.receive_live(waiting.expect("held"), &jobs, &ctx).is_none(), "then taken");
    }
}
