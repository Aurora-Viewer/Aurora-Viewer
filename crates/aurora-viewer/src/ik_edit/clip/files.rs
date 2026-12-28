//! Native files and codec work are prepared off the frame thread. Opening the
//! existing upload inspector never starts a paid upload automatically.
use super::*;
use std::{io::Read, path::PathBuf};

pub struct Prepared {
    pub name: String,
    pub bytes: Arc<Vec<u8>>,
    pub animation: Arc<Animation>,
}
#[derive(Clone, Copy)]
pub(super) enum Action {
    Load,
    LoadProject,
    SaveProject,
    Save {
        last_key_only: bool,
    },
    /// Write the clip as a `.bvh` file, for Blender and other BVH tools.
    ExportBvh {
        last_key_only: bool,
    },
    Import {
        last_key_only: bool,
    },
}
impl Action {
    /// Opening a file brings a document in and needs none to start from.
    pub(super) fn loads(self) -> bool {
        matches!(self, Self::Load | Self::LoadProject)
    }
    /// Reading or writing a BVH file needs the avatar's skeleton.
    pub(super) fn needs_skeleton(self) -> bool {
        matches!(self, Self::Load | Self::ExportBvh { .. })
    }
}
/// Couple mode's save or export: both people's documents, written beside
/// each other with the note of where B stands from A (`placement`).
pub(super) struct CoupleFiles {
    pub(super) a: Arc<Document>,
    pub(super) b: Arc<Document>,
    pub(super) position: Vec3,
    pub(super) yaw: f32,
}
pub(super) enum Output {
    Preview {
        revision: u64,
        start: u32,
        end: u32,
        result: Result<Arc<BoundAnim>, &'static str>,
    },
    Prepared(Prepared),
    Loaded(Document),
    Saved(PathBuf),
    Cancelled,
    Failed(String),
}
pub(super) fn read_bounded(mut reader: impl Read, maximum: usize) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    reader
        .by_ref()
        .take(maximum.saturating_add(1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > maximum {
        return Err(aurora_i18n::text("anim-edit-file-too-large").to_owned());
    }
    Ok(bytes)
}
fn read_file(path: impl AsRef<std::path::Path>) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    read_bounded(file, document::MAX_PROJECT_BYTES)
}
pub(super) fn load_document(
    bytes: &[u8],
    extension: &str,
    rig: &Rig,
    skeleton: Option<&aurora_assets::Skeleton>,
) -> Result<Document, String> {
    let animation = if extension.eq_ignore_ascii_case("bvh") {
        let skeleton = skeleton.ok_or_else(|| aurora_i18n::text("anim-edit-bvh-unavailable").to_owned())?;
        aurora_assets::import_animation::parse_bvh_for_edit(bytes, skeleton)
            .map_err(|error| error.to_string())?
            .animation
    } else if extension.eq_ignore_ascii_case("anim") {
        aurora_assets::anim::parse_animation_upload(bytes).map_err(|error| error.to_string())?
    } else {
        return Err(aurora_i18n::text("anim-edit-invalid").to_owned());
    };
    Document::from_animation(animation, rig).map_err(|key| aurora_i18n::text(key).to_owned())
}
/// Write through a temporary file beside the target, then rename it over:
/// a failed or interrupted save leaves the previous file whole.
pub(super) fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    let temp = path.with_extension(format!("{}.tmp", Uuid::new_v4()));
    let result = std::fs::write(&temp, bytes)
        .and_then(|()| std::fs::rename(&temp, path))
        .map_err(|error| error.to_string());
    if result.is_err() {
        let _ = std::fs::remove_file(temp);
    }
    result
}
pub fn basename(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c })
        .collect();
    let name = name.trim().trim_end_matches('.');
    if name.is_empty() {
        "animation".into()
    } else {
        name.chars().take(100).collect()
    }
}
pub(super) fn start(
    jobs: &Jobs,
    ctx: &egui::Context,
    tx: crossbeam_channel::Sender<Output>,
    document: Option<Arc<Document>>,
    action: Action,
    rig: Arc<Rig>,
    skeleton: Option<Arc<aurora_assets::Skeleton>>,
    couple: Option<CoupleFiles>,
) {
    let ctx = ctx.clone();
    jobs.execute(move || {
        let work = || -> Result<Output, String> {
            if let Some(couple) = couple {
                return write_couple(couple, action, skeleton.as_deref());
            }
            if matches!(action, Action::Load) {
                let Some(path) = rfd::FileDialog::new()
                    .add_filter(aurora_i18n::tr!("anim-edit-file-filter"), &["anim"])
                    .add_filter(aurora_i18n::tr!("anim-edit-bvh-filter"), &["bvh"])
                    .pick_file()
                else {
                    return Ok(Output::Cancelled);
                };
                let bytes = read_file(&path)?;
                let extension = path.extension().and_then(|ext| ext.to_str()).unwrap_or_default();
                return load_document(&bytes, extension, &rig, skeleton.as_deref()).map(Output::Loaded);
            }
            if matches!(action, Action::LoadProject) {
                let Some(path) = rfd::FileDialog::new()
                    .add_filter(aurora_i18n::tr!("anim-edit-project-filter"), &["auroraanim"])
                    .pick_file()
                else {
                    return Ok(Output::Cancelled);
                };
                let bytes = read_file(path)?;
                return Document::from_project_json(&bytes, &rig)
                    .map(Output::Loaded)
                    .map_err(|key| aurora_i18n::text(key).to_owned());
            }
            // every action below saves or exports the current document
            let document = document.ok_or_else(|| aurora_i18n::text("anim-edit-invalid").to_owned())?;
            if matches!(action, Action::SaveProject) {
                let Some(path) = rfd::FileDialog::new()
                    .add_filter(aurora_i18n::tr!("anim-edit-project-filter"), &["auroraanim"])
                    .set_file_name(format!("{}.auroraanim", basename(&document.name)))
                    .save_file()
                else {
                    return Ok(Output::Cancelled);
                };
                let bytes = document.project_json().map_err(|key| aurora_i18n::text(key).to_owned())?;
                write_atomic(&path, &bytes)?;
                return Ok(Output::Saved(path));
            }
            let last_key_only = match action {
                Action::Save { last_key_only } | Action::ExportBvh { last_key_only } | Action::Import { last_key_only } => last_key_only,
                _ => false,
            };
            let animation = document
                .animation_for_export(last_key_only)
                .map_err(|k| aurora_i18n::text(k).to_owned())?;
            if matches!(action, Action::ExportBvh { .. }) {
                let skeleton = skeleton.ok_or_else(|| aurora_i18n::text("anim-edit-bvh-export-unavailable").to_owned())?;
                let text = aurora_assets::import_animation::encode_bvh(&animation, &skeleton, document.fps).map_err(|e| e.to_string())?;
                let Some(path) = rfd::FileDialog::new()
                    .add_filter(aurora_i18n::tr!("anim-edit-bvh-filter"), &["bvh"])
                    .set_file_name(format!("{}.bvh", basename(&document.name)))
                    .save_file()
                else {
                    return Ok(Output::Cancelled);
                };
                write_atomic(&path, text.as_bytes())?;
                return Ok(Output::Saved(path));
            }
            let bytes = aurora_assets::import_animation::encode(&animation).map_err(|e| e.to_string())?;
            let animation = aurora_assets::anim::parse_animation_upload(&bytes).map_err(|e| e.to_string())?;
            let name = basename(&document.name);
            Ok(match action {
                Action::Load => unreachable!("file loading returned above"),
                Action::LoadProject | Action::SaveProject => unreachable!("project file operation returned above"),
                Action::ExportBvh { .. } => unreachable!("BVH export returned above"),
                Action::Import { .. } => Output::Prepared(Prepared {
                    name,
                    bytes: Arc::new(bytes),
                    animation: Arc::new(animation),
                }),
                Action::Save { .. } => {
                    let Some(path) = rfd::FileDialog::new()
                        .add_filter(aurora_i18n::tr!("anim-edit-file-filter"), &["anim"])
                        .set_file_name(format!("{name}.anim"))
                        .save_file()
                    else {
                        return Ok(Output::Cancelled);
                    };
                    write_atomic(&path, &bytes)?;
                    Output::Saved(path)
                }
            })
        };
        let output = work().unwrap_or_else(Output::Failed);
        let _ = tx.send(output);
        ctx.request_repaint();
    });
}

/// The two people's files in one folder: `<name> A` and `<name> B` (.anim,
/// or .bvh for an export), with `<name> placement.txt`, or `<name> 2`… when an
/// earlier couple is there: the folder dialog asks about no file. Both are
/// encoded before anything is written, so a failure leaves no half pair.
fn write_couple(couple: CoupleFiles, action: Action, skeleton: Option<&aurora_assets::Skeleton>) -> Result<Output, String> {
    let (bvh, last_key_only) = match action {
        Action::ExportBvh { last_key_only } => (true, last_key_only),
        Action::Save { last_key_only } => (false, last_key_only),
        _ => return Err(aurora_i18n::text("anim-edit-invalid").to_owned()),
    };
    let encode = |document: &Document| -> Result<Vec<u8>, String> {
        let animation = document
            .animation_for_export(last_key_only)
            .map_err(|k| aurora_i18n::text(k).to_owned())?;
        if bvh {
            let skeleton = skeleton.ok_or_else(|| aurora_i18n::text("anim-edit-bvh-export-unavailable").to_owned())?;
            aurora_assets::import_animation::encode_bvh(&animation, skeleton, document.fps)
                .map(String::into_bytes)
                .map_err(|e| e.to_string())
        } else {
            aurora_assets::import_animation::encode(&animation).map_err(|e| e.to_string())
        }
    };
    let a = encode(&couple.a)?;
    let b = encode(&couple.b)?;
    let Some(folder) = rfd::FileDialog::new().pick_folder() else {
        return Ok(Output::Cancelled);
    };
    let extension = if bvh { "bvh" } else { "anim" };
    let name = free_couple_name(&folder, &basename(&couple.a.name), extension);
    let first = folder.join(format!("{name} A.{extension}"));
    write_atomic(&first, &a)?;
    write_atomic(&folder.join(format!("{name} B.{extension}")), &b)?;
    let note = couple::placement_note(&name, couple.position, couple.yaw);
    write_atomic(&folder.join(format!("{name} placement.txt")), note.as_bytes())?;
    Ok(Output::Saved(first))
}

/// `name`, or the first of `name 2`, `name 3`… of which `folder` holds none of
/// the couple's three files.
pub(super) fn free_couple_name(folder: &std::path::Path, name: &str, extension: &str) -> String {
    let taken = |name: &str| {
        [
            format!("{name} A.{extension}"),
            format!("{name} B.{extension}"),
            format!("{name} placement.txt"),
        ]
        .iter()
        .any(|file| folder.join(file).exists())
    };
    let mut free = name.to_owned();
    let mut number = 2;
    while taken(&free) {
        free = format!("{name} {number}");
        number += 1;
    }
    free
}
