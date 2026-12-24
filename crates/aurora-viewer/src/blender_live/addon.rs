//! Ship both matching Blender package layouts and the Maya plug-in inside the
//! viewer, so the bridge needs no source checkout or Python installation
//! outside Blender or Maya.
use parking_lot::Mutex;
use std::{
    io::{Cursor, Write},
    sync::Arc,
};

// Built once at runtime, not const tables: the skeleton entry is taken
// from AvatarLibrary's one copy (skeleton_xml), and a const table
// materialized it again in this module when its initializer was
// evaluated here.
fn files() -> &'static [(&'static str, &'static [u8])] {
    static FILES: std::sync::LazyLock<Vec<(&'static str, &'static [u8])>> = std::sync::LazyLock::new(|| {
        vec![
            ("__init__.py", include_bytes!("../../../../blender/aurora_live/__init__.py")),
            ("compat.py", include_bytes!("../../../../blender/aurora_live/compat.py")),
            ("client.py", include_bytes!("../../../../blender/aurora_live/client.py")),
            ("exporter.py", include_bytes!("../../../../blender/aurora_live/exporter.py")),
            ("starter.py", include_bytes!("../../../../blender/aurora_live/starter.py")),
            ("lods.py", include_bytes!("../../../../blender/aurora_live/lods.py")),
            ("shape_apply.py", include_bytes!("../../../../blender/aurora_live/shape_apply.py")),
            (
                "shape_transfer.py",
                include_bytes!("../../../../blender/aurora_live/shape_transfer.py"),
            ),
            ("weights.py", include_bytes!("../../../../blender/aurora_live/weights.py")),
            ("materials.py", include_bytes!("../../../../blender/aurora_live/materials.py")),
            ("tracking.py", include_bytes!("../../../../blender/aurora_live/tracking.py")),
            ("rigging.py", include_bytes!("../../../../blender/aurora_live/rigging.py")),
            ("handles.py", include_bytes!("../../../../blender/aurora_live/handles.py")),
            ("posing.py", include_bytes!("../../../../blender/aurora_live/posing.py")),
            ("skinning.py", include_bytes!("../../../../blender/aurora_live/skinning.py")),
            ("tools_ui.py", include_bytes!("../../../../blender/aurora_live/tools_ui.py")),
            (
                "SKELETON-NOTICE.txt",
                include_bytes!("../../../../blender/aurora_live/SKELETON-NOTICE.txt"),
            ),
            ("avatar_skeleton.xml", crate::scene::avatar::AvatarLibrary::skeleton_xml()),
            (
                "blender_manifest.toml",
                include_bytes!("../../../../blender/aurora_live/blender_manifest.toml"),
            ),
            ("LICENSE", include_bytes!("../../../../LICENSE")),
            // The ported files' copyright blocks end with "See NOTICE.md" (#5838).
            ("NOTICE.md", include_bytes!("../../../../NOTICE.md")),
        ]
    });
    &FILES
}

/// The Maya plug-in: a drag-and-drop installer at the root, the package in
/// `aurora_live_maya/`. Its transport is the Blender plug-in's `client.py`,
/// which imports nothing from Blender.
fn maya_files() -> &'static [(&'static str, &'static [u8])] {
    static MAYA_FILES: std::sync::LazyLock<Vec<(&'static str, &'static [u8])>> = std::sync::LazyLock::new(|| {
        vec![
            ("install.mel", include_bytes!("../../../../maya/install.mel")),
            (
                "aurora_live_maya_install.py",
                include_bytes!("../../../../maya/aurora_live_maya_install.py"),
            ),
            (
                "aurora_live_maya/__init__.py",
                include_bytes!("../../../../maya/aurora_live_maya/__init__.py"),
            ),
            (
                "aurora_live_maya/aurora_live_command.py",
                include_bytes!("../../../../maya/aurora_live_maya/aurora_live_command.py"),
            ),
            (
                "aurora_live_maya/bindinfo.py",
                include_bytes!("../../../../maya/aurora_live_maya/bindinfo.py"),
            ),
            (
                "aurora_live_maya/build.py",
                include_bytes!("../../../../maya/aurora_live_maya/build.py"),
            ),
            (
                "aurora_live_maya/capture.py",
                include_bytes!("../../../../maya/aurora_live_maya/capture.py"),
            ),
            (
                "aurora_live_maya/controls.py",
                include_bytes!("../../../../maya/aurora_live_maya/controls.py"),
            ),
            (
                "aurora_live_maya/convert.py",
                include_bytes!("../../../../maya/aurora_live_maya/convert.py"),
            ),
            (
                "aurora_live_maya/lods.py",
                include_bytes!("../../../../maya/aurora_live_maya/lods.py"),
            ),
            (
                "aurora_live_maya/materials.py",
                include_bytes!("../../../../maya/aurora_live_maya/materials.py"),
            ),
            (
                "aurora_live_maya/mayastar.py",
                include_bytes!("../../../../maya/aurora_live_maya/mayastar.py"),
            ),
            (
                "aurora_live_maya/rig.py",
                include_bytes!("../../../../maya/aurora_live_maya/rig.py"),
            ),
            (
                "aurora_live_maya/rig_rules.py",
                include_bytes!("../../../../maya/aurora_live_maya/rig_rules.py"),
            ),
            (
                "aurora_live_maya/rigs.py",
                include_bytes!("../../../../maya/aurora_live_maya/rigs.py"),
            ),
            (
                "aurora_live_maya/session.py",
                include_bytes!("../../../../maya/aurora_live_maya/session.py"),
            ),
            (
                "aurora_live_maya/shape.py",
                include_bytes!("../../../../maya/aurora_live_maya/shape.py"),
            ),
            (
                "aurora_live_maya/shape_apply.py",
                include_bytes!("../../../../maya/aurora_live_maya/shape_apply.py"),
            ),
            (
                "aurora_live_maya/shape_rules.py",
                include_bytes!("../../../../maya/aurora_live_maya/shape_rules.py"),
            ),
            ("aurora_live_maya/ui.py", include_bytes!("../../../../maya/aurora_live_maya/ui.py")),
            (
                "aurora_live_maya/weights.py",
                include_bytes!("../../../../maya/aurora_live_maya/weights.py"),
            ),
            (
                "aurora_live_maya/avatar_skeleton.xml",
                crate::scene::avatar::AvatarLibrary::skeleton_xml(),
            ),
            (
                "aurora_live_maya/SKELETON-NOTICE.txt",
                include_bytes!("../../../../blender/aurora_live/SKELETON-NOTICE.txt"),
            ),
            (
                "aurora_live_maya/client.py",
                include_bytes!("../../../../blender/aurora_live/client.py"),
            ),
            // Next to the ported files whose copyright blocks end with "See NOTICE.md"
            // (#5838): the installer copies only `aurora_live_maya/`.
            ("aurora_live_maya/NOTICE.md", include_bytes!("../../../../NOTICE.md")),
            ("LICENSE", include_bytes!("../../../../LICENSE")),
        ]
    });
    &MAYA_FILES
}

pub(super) fn maya_archive() -> Result<Vec<u8>, String> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, bytes) in maya_files() {
        writer.start_file(*name, options).map_err(|error| error.to_string())?;
        writer.write_all(bytes).map_err(|error| error.to_string())?;
    }
    writer.finish().map(|cursor| cursor.into_inner()).map_err(|error| error.to_string())
}

pub(super) fn maya_version() -> &'static str {
    include_str!("../../../../maya/aurora_live_maya/__init__.py")
        .lines()
        .find_map(|line| line.strip_prefix("VERSION = \"").and_then(|v| v.strip_suffix('"')))
        .unwrap_or("unknown")
}

pub(super) fn archive(legacy: bool) -> Result<Vec<u8>, String> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, bytes) in files() {
        if legacy && *name == "blender_manifest.toml" {
            continue;
        }
        let path = if legacy {
            format!("aurora_live/{name}")
        } else {
            (*name).to_owned()
        };
        writer.start_file(path, options).map_err(|error| error.to_string())?;
        writer.write_all(bytes).map_err(|error| error.to_string())?;
    }
    writer.finish().map(|cursor| cursor.into_inner()).map_err(|error| error.to_string())
}

pub(super) fn version() -> &'static str {
    // The extension manifest is authoritative for both bundled layouts.
    include_str!("../../../../blender/aurora_live/blender_manifest.toml")
        .lines()
        .find_map(|line| line.strip_prefix("version = \"").and_then(|v| v.strip_suffix('"')))
        .unwrap_or("unknown")
}

#[derive(Default)]
pub struct Addon {
    pub legacy: bool,
    /// The Maya plug-in instead of a Blender package.
    pub maya: bool,
    pub busy: bool,
    pub saved: bool,
    pub error: Option<String>,
    result: Arc<Mutex<Option<Result<bool, String>>>>,
}

impl Addon {
    /// The Maya plug-in's save button.
    pub fn maya() -> Self {
        Self {
            maya: true,
            ..Default::default()
        }
    }

    pub fn poll(&mut self) {
        if let Some(result) = self.result.lock().take() {
            self.busy = false;
            match result {
                Ok(saved) => self.saved = saved,
                Err(error) => self.error = Some(error),
            }
        }
    }

    pub fn save(&mut self, jobs: &crate::scene::jobs::Jobs, ctx: &egui::Context) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.saved = false;
        self.error = None;
        let result = self.result.clone();
        let ctx = ctx.clone();
        let legacy = self.legacy;
        let maya = self.maya;
        jobs.execute(move || {
            let saved = (|| {
                let Some(path) = rfd::FileDialog::new()
                    .set_title(if maya {
                        aurora_i18n::tr!("blender-live-save-maya")
                    } else {
                        aurora_i18n::tr!("blender-live-save-addon")
                    })
                    .set_file_name(if maya {
                        "aurora-live-mesh-maya.zip"
                    } else if legacy {
                        "aurora-live-mesh-legacy.zip"
                    } else {
                        "aurora-live-mesh.zip"
                    })
                    .add_filter("ZIP", &["zip"])
                    .save_file()
                else {
                    return Ok(false);
                };
                let bytes = if maya { maya_archive()? } else { archive(legacy)? };
                crate::atomic_file::write(&path, &bytes).map_err(|error| error.to_string())?;
                Ok(true)
            })();
            *result.lock() = Some(saved);
            ctx.request_repaint();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn blender_live_bundled_packages_contain_matching_sources_in_both_installable_layouts() {
        for legacy in [false, true] {
            let bytes = archive(legacy).expect("archive");
            let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).expect("valid ZIP");
            assert_eq!(zip.len(), files().len() - usize::from(legacy));
            for (name, original) in files() {
                if legacy && *name == "blender_manifest.toml" {
                    assert!(zip.by_name("aurora_live/blender_manifest.toml").is_err());
                    continue;
                }
                let path = if legacy {
                    format!("aurora_live/{name}")
                } else {
                    (*name).to_owned()
                };
                let mut file = zip.by_name(&path).expect("entry");
                assert!(file.enclosed_name().is_some());
                let mut contents = Vec::new();
                file.read_to_end(&mut contents).expect("source");
                assert_eq!(contents.as_slice(), *original, "matching {path}");
            }
        }
    }

    #[test]
    fn blender_live_maya_package_carries_its_installer_package_and_the_shared_client() {
        let bytes = maya_archive().expect("archive");
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).expect("valid ZIP");
        assert_eq!(zip.len(), maya_files().len());
        for (name, original) in maya_files() {
            let mut file = zip.by_name(name).expect("entry");
            assert!(file.enclosed_name().is_some());
            let mut contents = Vec::new();
            file.read_to_end(&mut contents).expect("source");
            assert_eq!(contents.as_slice(), *original, "matching {name}");
        }
        let client = maya_files()
            .iter()
            .find(|(name, _)| *name == "aurora_live_maya/client.py")
            .expect("client");
        assert_eq!(client.1, include_bytes!("../../../../blender/aurora_live/client.py"));
        assert!(maya_version().split('.').count() == 3, "{}", maya_version());
    }

    #[test]
    fn blender_live_packages_ship_the_notice_their_ported_files_point_to() {
        // The ported Python files end their copyright block with "See
        // NOTICE.md": both ZIPs of the viewer and of package.py carry it (#5838).
        let notice = include_bytes!("../../../../NOTICE.md");
        for (archive, path) in [
            (archive(false).expect("archive"), "NOTICE.md"),
            (archive(true).expect("archive"), "aurora_live/NOTICE.md"),
            (maya_archive().expect("archive"), "aurora_live_maya/NOTICE.md"),
        ] {
            let mut zip = zip::ZipArchive::new(Cursor::new(archive)).expect("valid ZIP");
            let mut contents = Vec::new();
            zip.by_name(path).expect(path).read_to_end(&mut contents).expect("notice");
            assert_eq!(contents.as_slice(), notice.as_slice(), "{path}");
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for script in ["blender/package.py", "maya/package.py"] {
            let source = std::fs::read_to_string(root.join(script)).expect("package.py");
            assert!(source.contains("\"NOTICE.md\""), "NOTICE.md missing from {script}");
        }
    }

    #[test]
    fn blender_live_maya_package_lists_every_plugin_module() {
        // A module added to the plug-in must reach the viewer's ZIP and
        // package.py, or the installed plug-in fails to import it.
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../maya/aurora_live_maya");
        let package = std::fs::read_to_string(folder.join("../package.py")).expect("package.py");
        for entry in std::fs::read_dir(&folder).expect("plug-in folder") {
            let name = entry.expect("entry").file_name().to_string_lossy().into_owned();
            if !name.ends_with(".py") {
                continue;
            }
            let bundled = format!("aurora_live_maya/{name}");
            assert!(
                maya_files().iter().any(|(file, _)| *file == bundled),
                "{bundled} missing from MAYA_FILES"
            );
            assert!(package.contains(&format!("\"{name}\"")), "{name} missing from maya/package.py");
        }
    }
}
