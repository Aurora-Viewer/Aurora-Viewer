// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloaterposer.cpp, newview/fsjointpose.h,
//   newview/fsposeranimator.cpp
//     Copyright (c) 2024 Angeldark Raymaker @ Second Life
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Pose library, native animations and BVH files use the background job pool.
use super::*;
use document::{Document, LoadMode};
use std::{
    io::Read,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Clone)]
pub(super) struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub date: u64,
}
impl Entry {
    pub fn date_label(&self) -> String {
        // Proleptic Gregorian civil date from an epoch-day count (Hinnant).
        let z = self.date as i64 / 86400 + 719468;
        let era = z / 146097;
        let doe = z - era * 146097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
        let mut year = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = mp + if mp < 10 { 3 } else { -9 };
        year += i64::from(month <= 2);
        format!("{year:04}-{month:02}-{day:02}")
    }
}
pub(super) enum Loaded {
    Pose(Document, LoadMode),
    Animation(aurora_assets::Animation, LoadMode),
}
enum Output {
    Listed(Vec<Entry>),
    Loaded(Uuid, Loaded),
    /// The files a save would replace, to be asked about first.
    Overwrite(Save, Vec<PathBuf>),
    /// The pose file, and whether its `.bvh` was written beside it.
    Saved(PathBuf, bool),
    /// Saved outside the library by Save as…
    SavedTo(PathBuf, bool),
    Prepared(clip::Prepared),
    /// A folder of Legacy Viewer poses converted into the library.
    ImportedFolder(legacy_pose::Imported),
    Failed(String),
    Cancelled,
}
pub(super) enum Job {
    List,
    Load(Option<PathBuf>, LoadMode, Uuid),
    Save(Save),
    Import(Arc<SubjectPose>, String, i32),
    /// Convert a folder of Legacy Viewer or Alchemy poses into the library:
    /// the one given, or the one chosen in the folder dialog.
    ImportLegacyFolder(Option<PathBuf>),
}
/// Whether a library entry named `name` shows under the search `filter`
/// (case-insensitive, anywhere in the name).
pub(super) fn filter_matches(name: &str, filter: &str) -> bool {
    name.to_lowercase().contains(&filter.to_lowercase())
}
/// A save request. `pick` asks for the file in the system dialog (Save as…)
/// instead of the library: the dialog asks about the file of the name typed
/// itself, and `confirm` only applies to the library.
#[derive(Clone)]
pub(super) struct Save {
    pub document: Document,
    pub pose: Arc<SubjectPose>,
    pub bvh: bool,
    pub unlock: bool,
    pub confirm: bool,
    pub pick: bool,
    /// The pose file, once the user was asked what it replaces.
    pub to: Option<PathBuf>,
    /// The files the user was asked about: Replace is for these alone, not
    /// for one that appeared beside them while the question was open.
    pub agreed: Vec<PathBuf>,
}
/// The file the system dialog asked about replacing: the name `typed`, if it
/// is there. It asks nothing about a new one, which may still appear before
/// the save.
fn dialog_agreed(typed: &Path) -> Option<PathBuf> {
    typed.exists().then(|| typed.to_owned())
}
/// The existing files that a save to `pose`, and to `bvh` beside it, would
/// replace, without the `agreed` ones: first the file the system dialog asked
/// about (it knows neither the extension `pose_file` adds nor the `.bvh`),
/// then those the viewer asked about.
fn replaced(pose: &Path, bvh: Option<&Path>, agreed: &[PathBuf]) -> Vec<PathBuf> {
    [Some(pose), bvh]
        .into_iter()
        .flatten()
        .filter(|path| !agreed.iter().any(|a| a == path) && path.exists())
        .map(Path::to_owned)
        .collect()
}
/// The pose file a Save as… writes: the chosen name, with
/// `.aurora-pose.json` added when it does not already end in `.json`, so
/// that the library and Open a file find it.
fn pose_file(path: PathBuf) -> PathBuf {
    let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    if name.ends_with(".json") {
        path
    } else {
        let mut name = path.file_name().unwrap_or_default().to_os_string();
        name.push(".aurora-pose.json");
        path.with_file_name(name)
    }
}
/// What Save answers: where the pose went, and its `.bvh` when Also .bvh
/// wrote one. Without it nothing said that the option had done anything
/// (#5275).
pub(super) fn saved_message(pose: &Path, bvh: bool) -> String {
    let path = pose.display().to_string();
    if bvh {
        let bvh = bvh_file(pose).display().to_string();
        aurora_i18n::tr!("poser-saved-with-bvh", path = path.as_str(), bvh = bvh.as_str()).to_string()
    } else {
        aurora_i18n::tr!("poser-saved-to", path = path.as_str()).to_string()
    }
}
/// The `.bvh` written next to a pose file: its name without
/// `.aurora-pose.json` (or `.json`).
fn bvh_file(pose: &Path) -> PathBuf {
    let name = pose.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let lower = name.to_lowercase();
    let stem = [".aurora-pose.json", ".json"]
        .iter()
        .find(|ext| lower.ends_with(*ext))
        .map_or(name.as_str(), |ext| &name[..name.len() - ext.len()]);
    pose.with_file_name(format!("{stem}.bvh"))
}
pub(super) struct Service {
    pub entries: Vec<Entry>,
    pub busy: bool,
    pub message: Option<String>,
    pub selected: Option<usize>,
    pub saved_path: Option<PathBuf>,
    pub filter: String,
    /// The saved pose was just selected: the library list scrolls to it once.
    pub scroll_to_selected: bool,
    pub job: Option<Job>,
    pub ready: bool,
    pub prepared: Vec<clip::Prepared>,
    /// A save waiting for the user to agree to the files it replaces.
    pub overwrite: Option<(Save, Vec<PathBuf>)>,
    tx: crossbeam_channel::Sender<Output>,
    rx: crossbeam_channel::Receiver<Output>,
}
impl Default for Service {
    fn default() -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        Self {
            entries: Vec::new(),
            busy: false,
            message: None,
            selected: None,
            saved_path: None,
            filter: String::new(),
            scroll_to_selected: false,
            job: None,
            ready: false,
            prepared: Vec::new(),
            overwrite: None,
            tx,
            rx,
        }
    }
}
/// Write `bytes` to `path` in `dir` through a temporary file, so that a
/// failure leaves no half-written pose in the library.
pub(super) fn write_atomic(dir: &Path, path: &Path, bytes: &[u8]) -> Result<(), String> {
    let temp = dir.join(format!("{}.tmp", Uuid::new_v4()));
    let written = std::fs::write(&temp, bytes).and_then(|()| std::fs::rename(&temp, path));
    if written.is_err() {
        // (a full disk leaves a part of it)
        let _ = std::fs::remove_file(&temp);
    }
    written.map_err(|e| e.to_string())
}
/// The system's own rename that refuses to replace a file: an error of another
/// kind than `AlreadyExists` where the system or the volume has none.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn rename_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let c = |path: &Path| std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(std::io::Error::from);
    let (from, to) = (c(from)?, c(to)?);
    // SAFETY: both are NUL-terminated strings that live through the call,
    // which keeps neither.
    #[cfg(target_os = "linux")]
    let done = unsafe { libc::renameat2(libc::AT_FDCWD, from.as_ptr(), libc::AT_FDCWD, to.as_ptr(), libc::RENAME_NOREPLACE) };
    // SAFETY: as above.
    #[cfg(target_os = "macos")]
    let done = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) };
    if done == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}
#[cfg(windows)]
fn rename_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
    let wide = |path: &Path| path.as_os_str().encode_wide().chain(Some(0)).collect::<Vec<u16>>();
    let (from, to) = (wide(from), wide(to));
    // SAFETY: both are NUL-terminated UTF-16 strings that live through the
    // call, which keeps neither.
    let done = unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) };
    if done != 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}
/// Moves `from` to `to`, never over a file that is there, even since a moment
/// (`AlreadyExists`): the whole contents appear at once.
fn move_new(from: &Path, to: &Path) -> std::io::Result<()> {
    let there = |e: &std::io::Error| e.kind() == std::io::ErrorKind::AlreadyExists;
    match rename_new(from, to) {
        Err(e) if !there(&e) => {}
        done => return done,
    }
    match std::fs::hard_link(from, to) {
        Ok(()) => {
            let _ = std::fs::remove_file(from);
            Ok(())
        }
        Err(e) if there(&e) => Err(e),
        // a volume with neither: the name is taken with an empty file, which
        // the library leaves out as it does a missing one, and the contents
        // take its place at once
        Err(_) => {
            drop(std::fs::File::create_new(to)?);
            std::fs::rename(from, to).inspect_err(|_| {
                if to.metadata().is_ok_and(|there| there.len() == 0) {
                    let _ = std::fs::remove_file(to);
                }
            })
        }
    }
}
/// One file of a save being published ([`publish`]).
struct Staged<'a> {
    path: &'a Path,
    bytes: &'a [u8],
    /// The new contents, whole on the disk before anything is replaced.
    temp: PathBuf,
    /// What the file replaced, until every file is there.
    previous: PathBuf,
    published: bool,
}
impl Staged<'_> {
    /// Puts the file at its place. `replace`: over the one there; otherwise
    /// one that is there, even since a moment, is left alone (`AlreadyExists`).
    fn publish(&mut self, replace: bool) -> std::io::Result<()> {
        if replace {
            if self.path.symlink_metadata().is_ok() {
                // (a copy on a volume without hard links)
                std::fs::hard_link(self.path, &self.previous).or_else(|_| std::fs::copy(self.path, &self.previous).map(drop))?;
            }
            std::fs::rename(&self.temp, self.path)?;
        } else {
            move_new(&self.temp, self.path)?;
        }
        self.published = true;
        Ok(())
    }
    /// Puts back what was there before. The file at its place is taken away
    /// first and looked at: one another writer put there since is not ours to
    /// remove, and goes back. The error names every copy that stays on the
    /// disk when what was there could not be put back.
    fn undo(&self) -> Result<(), String> {
        if !self.published {
            return Ok(());
        }
        // every copy that stays is named: the one given, and what our file
        // had replaced
        let left = |kept: &Path, e: std::io::Error| {
            log::warn!("poser: a failed save could not be undone: {e}");
            let mut copies = vec![kept.display().to_string()];
            if kept != self.previous && self.previous.exists() {
                copies.push(self.previous.display().to_string());
            }
            let (path, kept) = (self.path.display().to_string(), copies.join(", "));
            aurora_i18n::tr!("poser-save-not-undone", path = path.as_str(), kept = kept.as_str()).to_string()
        };
        let aside = self.previous.with_extension("aside.tmp");
        let ours = match std::fs::rename(self.path, &aside) {
            Ok(()) => std::fs::read(&aside).is_ok_and(|bytes| bytes == self.bytes),
            // (removed since)
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
            Err(e) => return Err(left(if self.previous.exists() { &self.previous } else { self.path }, e)),
        };
        if !ours {
            move_new(&aside, self.path).map_err(|e| left(&aside, e))?;
            // (its writer saw our file, not the one we replaced)
            return if self.previous.exists() {
                Err(left(&self.previous, std::io::ErrorKind::AlreadyExists.into()))
            } else {
                Ok(())
            };
        }
        let _ = std::fs::remove_file(&aside);
        if self.previous.exists() {
            move_new(&self.previous, self.path).map_err(|e| left(&self.previous, e))?;
        }
        Ok(())
    }
}
/// Writes the files of one save, a pose and its `.bvh`: all of them, or none
/// and what was there stays. Only the `agreed` ones may be replaced (`None`:
/// any); the answer is one that appeared since the user was asked, nothing
/// being written then. What could not be put back is an error, never a
/// question.
fn publish(files: &[(&Path, &[u8])], agreed: Option<&[PathBuf]>) -> Result<Option<PathBuf>, String> {
    let mut staged: Vec<Staged> = files
        .iter()
        .map(|&(path, bytes)| {
            let id = Uuid::new_v4();
            Staged {
                path,
                bytes,
                temp: path.with_file_name(format!("{id}.tmp")),
                previous: path.with_file_name(format!("{id}.old.tmp")),
                published: false,
            }
        })
        .collect();
    let mut taken = None;
    let written = staged
        .iter()
        .try_for_each(|file| std::fs::write(&file.temp, file.bytes))
        .and_then(|()| {
            staged.iter_mut().try_for_each(|file| {
                let replace = agreed.is_none_or(|agreed| agreed.iter().any(|a| a == file.path));
                file.publish(replace).inspect_err(|e| {
                    if !replace && e.kind() == std::io::ErrorKind::AlreadyExists {
                        taken = Some(file.path.to_owned());
                    }
                })
            })
        });
    let mut undone = Ok(());
    for file in staged.iter().rev() {
        // (gone already, but after a failure or for a new file)
        let _ = std::fs::remove_file(&file.temp);
        let undo = if written.is_err() { file.undo() } else { Ok(()) };
        if undo.is_ok() {
            let _ = std::fs::remove_file(&file.previous);
        }
        undone = undone.and(undo);
    }
    undone?;
    match written {
        Err(e) if taken.is_none() => Err(e.to_string()),
        _ => Ok(taken),
    }
}
pub(super) fn read(path: &Path) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|e| e.to_string())?
        .take(4 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 4 * 1024 * 1024 {
        return Err(aurora_i18n::tr!("poser-file-too-large").to_string());
    }
    Ok(bytes)
}
/// Encode the local channels returned by Session::authored. As with the
/// Legacy BVH importer's reference frame, a joint at rest needs no track.
/// Rotation and translation are independent in the native animation format.
pub(super) fn native(rig: &Rig, pose: &SubjectPose, name: String, priority: i32) -> Result<clip::Prepared, String> {
    use aurora_assets::anim::{JointMotion, PosKey, RotKey};
    let mut animation = clip::document::Document::new().meta;
    animation.base_priority = priority;
    let times = [0.0, animation.duration];
    // a joint left out of the pose (its switch off) writes no track: the
    // animations under the pose keep it (FSPoserJoint's enabled state)
    let posed = |bone: usize| pose.enabled.get(bone).copied().unwrap_or(false);
    for (bone, joint_name) in rig
        .canonical_names
        .iter()
        .enumerate()
        .filter(|(bone, name)| name.starts_with('m') && posed(*bone))
    {
        let rotation = pose.rotations[bone];
        let rest = rig.local_rot[bone];
        // q and -q encode the same rotation. Compare their components to
        // retain small facial edits below the resolution of a quaternion dot.
        let rotated = pose.hold_rotation[bone] || (rotation - rest).length_squared().min((rotation + rest).length_squared()) > 1e-10;
        let offset = pose.positions[bone] - rig.local_pos[bone];
        // A complete native pose also anchors the pelvis at its neutral
        // offset. Ordinary rotation-only poses leave its translation free.
        let moved = offset.length_squared() > 1e-10 || (bone == rig.pelvis && pose.hold_rotation[bone]);
        if rotated || moved {
            let position = if bone == rig.pelvis { offset } else { pose.positions[bone] };
            if moved && position.abs().max_element() > 5.0 {
                return Err(aurora_i18n::text("anim-edit-pelvis-bound").to_owned());
            }
            animation.joints.push(JointMotion {
                joint_name: joint_name.clone(),
                priority: -1,
                rot_keys: if rotated {
                    times.map(|time| RotKey { time, rotation }).to_vec()
                } else {
                    Vec::new()
                },
                pos_keys: if moved {
                    times.map(|time| PosKey { time, position }).to_vec()
                } else {
                    Vec::new()
                },
            });
        }
    }
    if animation.joints.is_empty() {
        return Err(aurora_i18n::text("anim-edit-no-bones").to_owned());
    }
    let bytes = aurora_assets::import_animation::encode(&animation).map_err(|e| e.to_string())?;
    let animation = aurora_assets::anim::parse_animation_upload(&bytes).map_err(|e| e.to_string())?;
    Ok(clip::Prepared {
        name,
        bytes: Arc::new(bytes),
        animation: Arc::new(animation),
    })
}
fn list(root: &Path, rig: &Rig) -> Result<Vec<Entry>, String> {
    let mut out = Vec::new();
    if !root.exists() {
        return Ok(out);
    }
    // the library of a long-time Legacy Viewer user can hold thousands of poses
    for entry in std::fs::read_dir(root).map_err(|e| e.to_string())?.take(4096) {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.is_file()
            && path.file_name().is_some_and(|n| n.to_string_lossy().ends_with(".aurora-pose.json"))
            && let Ok(document) = read(&path).and_then(|bytes| serde_json::from_slice::<Document>(&bytes).map_err(|e| e.to_string()))
        {
            if !document.valid(rig) {
                continue;
            }
            let date = path
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map_or(0, |t| t.as_secs());
            out.push(Entry {
                path,
                name: document.name,
                date,
            });
        }
    }
    out.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| a.name.cmp(&b.name)));
    Ok(out)
}
impl Service {
    pub fn tick(
        &mut self,
        jobs: &Jobs,
        ctx: &egui::Context,
        owner: Uuid,
        rig: Arc<Rig>,
        skeleton: Option<&aurora_assets::Skeleton>,
    ) -> Vec<(Uuid, Loaded)> {
        let mut loaded = Vec::new();
        while let Ok(output) = self.rx.try_recv() {
            self.busy = false;
            match output {
                Output::Listed(entries) => {
                    let saved_path = self.saved_path.take();
                    let kept = self.selected.and_then(|i| self.entries.get(i)).map(|e| e.path.clone());
                    let from_save = kept.is_none() && saved_path.is_some();
                    let selected = kept.or(saved_path);
                    self.selected = selected.and_then(|path| entries.iter().position(|e| e.path == path));
                    // the pose just saved: shown even under a search that
                    // would hide it, and scrolled to once
                    if from_save && let Some(entry) = self.selected.and_then(|i| entries.get(i)) {
                        if !filter_matches(&entry.name, &self.filter) {
                            self.filter.clear();
                        }
                        self.scroll_to_selected = true;
                    }
                    self.entries = entries;
                    self.ready = true;
                }
                Output::Loaded(subject, value) => loaded.push((subject, value)),
                Output::Overwrite(save, files) => self.overwrite = Some((save, files)),
                Output::Prepared(value) => self.prepared.push(value),
                Output::Saved(path, bvh) => {
                    self.ready = false;
                    self.selected = None;
                    self.message = Some(saved_message(&path, bvh));
                    self.saved_path = Some(path);
                }
                Output::SavedTo(path, bvh) => {
                    self.ready = false;
                    self.message = Some(saved_message(&path, bvh));
                }
                Output::ImportedFolder(imported) => {
                    self.ready = false;
                    self.message = Some(
                        aurora_i18n::tr!(
                            "poser-imported",
                            added = imported.added,
                            kept = imported.kept,
                            unreadable = imported.unreadable
                        )
                        .to_string(),
                    );
                }
                Output::Failed(message) => {
                    self.message = Some(message);
                    self.ready = true;
                }
                Output::Cancelled => {}
            }
        }
        if self.busy {
            return loaded;
        }
        let Some(job) = self.job.take().or_else(|| (!self.ready).then_some(Job::List)) else {
            return loaded;
        };
        self.busy = true;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let skeleton = skeleton.cloned().map(Arc::new);
        let root = crate::settings::account_dir(&owner).join("poses");
        jobs.execute(move || {
            let work = || -> Result<Output, String> {
                Ok(match job {
                    Job::List => Output::Listed(list(&root, &rig)?),
                    Job::Load(path, mode, subject) => {
                        let path = match path {
                            Some(p) => p,
                            None => {
                                let mut dialog = rfd::FileDialog::new();
                                if root.is_dir() {
                                    dialog = dialog.set_directory(&root);
                                }
                                let Some(p) = dialog
                                    .add_filter(aurora_i18n::tr!("poser-file-filter"), &["json", "xml", "anim", "bvh"])
                                    .pick_file()
                                else {
                                    return Ok(Output::Cancelled);
                                };
                                p
                            }
                        };
                        let bytes = read(&path)?;
                        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("anim")) {
                            Output::Loaded(
                                subject,
                                Loaded::Animation(
                                    aurora_assets::anim::parse_animation_upload(&bytes).map_err(|e| e.to_string())?,
                                    mode,
                                ),
                            )
                        } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("bvh")) {
                            let skeleton = skeleton.as_ref().ok_or_else(|| aurora_i18n::tr!("anim-edit-invalid").to_string())?;
                            Output::Loaded(
                                subject,
                                Loaded::Animation(
                                    aurora_assets::import_animation::parse_bvh_pose(&bytes, skeleton)
                                        .map_err(|e| e.to_string())?
                                        .animation,
                                    mode,
                                ),
                            )
                        } else if legacy_pose::is_pose_file(&path) {
                            let document = legacy_pose::document(&bytes, legacy_pose::pose_name(&path), &rig)?;
                            Output::Loaded(subject, Loaded::Pose(document, mode))
                        } else {
                            let document: Document = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                            if !document.valid(&rig) {
                                return Err(aurora_i18n::tr!("anim-edit-invalid").to_string());
                            }
                            Output::Loaded(subject, Loaded::Pose(document, mode))
                        }
                    }
                    Job::Save(Save {
                        document,
                        pose,
                        bvh,
                        unlock,
                        confirm,
                        pick,
                        to,
                        mut agreed,
                    }) => {
                        if !document.valid(&rig) {
                            return Err(aurora_i18n::tr!("anim-edit-invalid").to_string());
                        }
                        let name = clip::files::basename(&document.name);
                        let asked = to.is_some();
                        let path = if let Some(path) = to {
                            path
                        } else if pick {
                            // Best effort: the dialog opens in the library when it exists.
                            let _ = std::fs::create_dir_all(&root);
                            let Some(path) = rfd::FileDialog::new()
                                .set_directory(&root)
                                .set_file_name(format!("{name}.aurora-pose.json"))
                                .add_filter(aurora_i18n::tr!("poser-pose-filter"), &["json"])
                                .save_file()
                            else {
                                return Ok(Output::Cancelled);
                            };
                            agreed.extend(dialog_agreed(&path));
                            pose_file(path)
                        } else {
                            root.join(format!("{name}.aurora-pose.json"))
                        };
                        let bvh_path = bvh_file(&path);
                        let asks = asked || pick || confirm;
                        let mut files = if asks {
                            replaced(&path, bvh.then_some(bvh_path.as_path()), &agreed)
                        } else {
                            Vec::new()
                        };
                        if files.is_empty() {
                            let bytes = serde_json::to_vec_pretty(&document).map_err(|e| e.to_string())?;
                            let motion = if bvh { Some(bvh::encode(&rig, &pose, unlock)?) } else { None };
                            std::fs::create_dir_all(path.parent().unwrap_or(&root)).map_err(|e| e.to_string())?;
                            let mut outputs = vec![(path.as_path(), bytes.as_slice())];
                            outputs.extend(motion.as_ref().map(|motion| (bvh_path.as_path(), motion.as_bytes())));
                            // (one that appeared since `replaced` looked)
                            files.extend(publish(&outputs, asks.then_some(agreed.as_slice()))?);
                        }
                        if !files.is_empty() {
                            agreed.extend(files.iter().cloned());
                            let save = Save {
                                document,
                                pose,
                                bvh,
                                unlock,
                                confirm,
                                pick,
                                to: Some(path),
                                agreed,
                            };
                            return Ok(Output::Overwrite(save, files));
                        }
                        if path.parent().unwrap_or(&root) != root {
                            Output::SavedTo(path, bvh)
                        } else {
                            Output::Saved(path, bvh)
                        }
                    }
                    Job::Import(pose, name, priority) => Output::Prepared(native(&rig, &pose, name, priority)?),
                    Job::ImportLegacyFolder(folder) => {
                        let folder = match folder {
                            Some(folder) => folder,
                            None => {
                                let mut dialog = rfd::FileDialog::new().set_title(aurora_i18n::tr!("poser-import-legacy-title"));
                                if let Some(dir) = legacy_pose::default_folder() {
                                    dialog = dialog.set_directory(dir);
                                }
                                let Some(folder) = dialog.pick_folder() else {
                                    return Ok(Output::Cancelled);
                                };
                                folder
                            }
                        };
                        Output::ImportedFolder(legacy_pose::import_folder(&folder, &root, &rig)?)
                    }
                })
            };
            let _ = tx.send(work().unwrap_or_else(Output::Failed));
            ctx.request_repaint();
        });
        loaded
    }
}
#[cfg(test)]
mod save_as_tests {
    use super::{Staged, bvh_file, dialog_agreed, move_new, pose_file, publish, rename_new, replaced, write_atomic};
    use std::path::{Path, PathBuf};

    #[test]
    fn pose_file_adds_the_pose_extension_unless_json() {
        assert_eq!(pose_file(PathBuf::from("/d/Wave")), Path::new("/d/Wave.aurora-pose.json"));
        assert_eq!(pose_file(PathBuf::from("/d/Wave.v2")), Path::new("/d/Wave.v2.aurora-pose.json"));
        assert_eq!(
            pose_file(PathBuf::from("/d/Wave.aurora-pose.json")),
            Path::new("/d/Wave.aurora-pose.json")
        );
        assert_eq!(pose_file(PathBuf::from("/d/Wave.JSON")), Path::new("/d/Wave.JSON"));
    }

    /// The dialog asked about "Wave" alone: the pose its extension leads to
    /// and the .bvh beside it are the viewer's to ask about.
    #[test]
    fn save_as_asks_about_the_files_the_dialog_did_not() {
        let dir = std::env::temp_dir().join(format!("aurora-pose-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let typed = dir.join("Wave");
        let pose = pose_file(typed.clone());
        let bvh = bvh_file(&pose);
        let agreed = [typed];
        assert!(replaced(&pose, Some(&bvh), &agreed).is_empty());
        std::fs::write(&pose, "pose").unwrap();
        std::fs::write(&bvh, "bvh").unwrap();
        assert_eq!(replaced(&pose, Some(&bvh), &agreed), [pose.clone(), bvh.clone()]);
        assert_eq!(replaced(&pose, None, &agreed), std::slice::from_ref(&pose));
        // the whole name typed: the dialog asked about the pose
        let agreed = [pose.clone()];
        assert_eq!(replaced(&pose, Some(&bvh), &agreed), [bvh]);
        assert!(replaced(&pose, None, &agreed).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Replace is for the files the question named: a .bvh that appears
    /// beside the pose while it is open is asked about too.
    #[test]
    fn a_file_that_appears_during_the_question_is_asked_about() {
        let dir = std::env::temp_dir().join(format!("aurora-pose-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let pose = dir.join("Wave.aurora-pose.json");
        let bvh = bvh_file(&pose);
        std::fs::write(&pose, "pose").unwrap();
        let mut agreed = replaced(&pose, Some(&bvh), &[]);
        assert_eq!(agreed, std::slice::from_ref(&pose));
        assert!(replaced(&pose, Some(&bvh), &agreed).is_empty());
        std::fs::write(&bvh, "another program's").unwrap();
        let more = replaced(&pose, Some(&bvh), &agreed);
        assert_eq!(more, std::slice::from_ref(&bvh));
        agreed.extend(more);
        assert!(replaced(&pose, Some(&bvh), &agreed).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A Save as… to a new name, beside a .bvh to replace: the pose that
    /// appears while that question is open is asked about, which the dialog
    /// did not do.
    #[test]
    fn a_pose_that_appears_after_the_dialog_is_asked_about() {
        let dir = std::env::temp_dir().join(format!("aurora-pose-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let pose = dir.join("Wave.aurora-pose.json");
        let bvh = bvh_file(&pose);
        std::fs::write(&bvh, "bvh").unwrap();
        let mut agreed: Vec<PathBuf> = dialog_agreed(&pose).into_iter().collect();
        agreed.extend(replaced(&pose, Some(&bvh), &agreed));
        assert_eq!(agreed, std::slice::from_ref(&bvh));
        std::fs::write(&pose, "another program's").unwrap();
        assert_eq!(replaced(&pose, Some(&bvh), &agreed), std::slice::from_ref(&pose));
        // one that was there is the dialog's question
        assert_eq!(dialog_agreed(&pose), Some(pose));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A pose and its .bvh are written both or not at all, and a file that
    /// appears after the last look is not replaced without a question.
    #[test]
    fn a_pose_and_its_bvh_are_published_together() {
        let dir = std::env::temp_dir().join(format!("aurora-pose-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (pose, bvh) = (dir.join("Wave.aurora-pose.json"), dir.join("Wave.bvh"));
        let read = |path: &Path| std::fs::read_to_string(path).unwrap();
        let count = || std::fs::read_dir(&dir).unwrap().count();
        let files: [(&Path, &[u8]); 2] = [(&pose, b"new pose"), (&bvh, b"new bvh")];
        // the .bvh appeared: the new pose does not stay without it
        std::fs::write(&bvh, "another program's").unwrap();
        assert_eq!(publish(&files, Some(&[])), Ok(Some(bvh.clone())));
        assert!(!pose.exists() && read(&bvh) == "another program's" && count() == 1);
        // nor over the one it replaces
        std::fs::write(&pose, "old pose").unwrap();
        assert_eq!(publish(&files, Some(std::slice::from_ref(&pose))), Ok(Some(bvh.clone())));
        assert!(read(&pose) == "old pose" && count() == 2);
        // the .bvh cannot be written (a folder at its place)
        std::fs::remove_file(&bvh).unwrap();
        std::fs::create_dir_all(bvh.join("inside")).unwrap();
        assert!(publish(&files, None).is_err());
        assert!(read(&pose) == "old pose" && count() == 2);
        // agreed to, or nothing to ask: both
        std::fs::remove_dir_all(&bvh).unwrap();
        assert_eq!(publish(&files, Some(std::slice::from_ref(&pose))), Ok(None));
        assert!(read(&pose) == "new pose" && read(&bvh) == "new bvh" && count() == 2);
        std::fs::write(&bvh, "old bvh").unwrap();
        assert_eq!(publish(&files, None), Ok(None));
        assert!(read(&bvh) == "new bvh" && count() == 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Undoing a save removes our own file only: one another writer put at its
    /// place stays, and what ours had replaced is kept and named.
    #[test]
    fn undoing_a_save_leaves_another_writers_pose() {
        let dir = std::env::temp_dir().join(format!("aurora-pose-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let pose = dir.join("Wave.aurora-pose.json");
        let count = || std::fs::read_dir(&dir).unwrap().count();
        let read = |path: &Path| std::fs::read_to_string(path).unwrap();
        let staged = || Staged {
            path: &pose,
            bytes: b"ours",
            temp: dir.join("new.tmp"),
            previous: dir.join("old.tmp"),
            published: false,
        };
        let publish_ours = |replace: bool| {
            let mut file = staged();
            std::fs::write(&file.temp, file.bytes).unwrap();
            file.publish(replace).unwrap();
            assert_eq!(read(&pose), "ours");
            file
        };
        // a new pose, ours still: gone
        assert_eq!(publish_ours(false).undo(), Ok(()));
        assert_eq!(count(), 0);
        // a new pose another writer replaced since: theirs stays
        let file = publish_ours(false);
        std::fs::write(dir.join("theirs"), "theirs").unwrap();
        std::fs::rename(dir.join("theirs"), &pose).unwrap();
        assert_eq!(file.undo(), Ok(()));
        assert!(read(&pose) == "theirs" && count() == 1);
        // over an older one: it comes back
        assert_eq!(publish_ours(true).undo(), Ok(()));
        assert!(read(&pose) == "theirs" && count() == 1);
        // over an older one, and replaced since: theirs stays, the older one
        // is kept beside it and named, as an error
        let file = publish_ours(true);
        std::fs::write(dir.join("newer"), "newer").unwrap();
        std::fs::rename(dir.join("newer"), &pose).unwrap();
        let error = file.undo().unwrap_err();
        assert!(error.contains("old.tmp"), "{error}");
        assert!(read(&pose) == "newer" && read(&file.previous) == "theirs" && count() == 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_new_file_never_takes_the_place_of_another() {
        let dir = std::env::temp_dir().join(format!("aurora-pose-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (from, to) = (dir.join("new.tmp"), dir.join("Wave.bvh"));
        std::fs::write(&from, "new").unwrap();
        std::fs::write(&to, "theirs").unwrap();
        for moved in [rename_new(&from, &to), move_new(&from, &to)] {
            assert_eq!(moved.unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
            assert_eq!(std::fs::read_to_string(&to).unwrap(), "theirs");
            assert!(from.exists());
        }
        std::fs::remove_file(&to).unwrap();
        move_new(&from, &to).unwrap();
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "new");
        assert!(!from.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_rename_leaves_no_temporary_file() {
        let dir = std::env::temp_dir().join(format!("aurora-pose-{}", uuid::Uuid::new_v4()));
        // (a folder at the target's place: nothing can be renamed over it)
        let target = dir.join("Wave.bvh");
        std::fs::create_dir_all(target.join("inside")).unwrap();
        assert!(write_atomic(&dir, &target, b"bvh").is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn bvh_sits_next_to_the_pose_without_its_extension() {
        assert_eq!(bvh_file(Path::new("/d/Wave.aurora-pose.json")), Path::new("/d/Wave.bvh"));
        assert_eq!(bvh_file(Path::new("/d/Wave.Aurora-Pose.JSON")), Path::new("/d/Wave.bvh"));
        assert_eq!(bvh_file(Path::new("/d/Wave.json")), Path::new("/d/Wave.bvh"));
    }
}
