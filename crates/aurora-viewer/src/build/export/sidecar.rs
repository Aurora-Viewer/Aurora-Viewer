//! Plan the image and material files on the export thread. Only the model
//! selected in the dialog may replace an existing file. If publication fails
//! or the session ends, earlier models still have their original sidecars.

use super::{Format, ImageFormat, TextureFiles};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Keep the names assigned to siblings even when a file already occupies
/// another name in the same batch. The write itself also refuses collisions.
fn available(model: &Path, stem: &str, extension: &str, reserved: &mut HashSet<String>) -> String {
    let mut suffix = 1u64;
    loop {
        let name = if suffix == 1 { stem.to_owned() } else { format!("{stem}_{suffix}") };
        let key = name.to_lowercase();
        if (suffix == 1 || !reserved.contains(&key)) && fs::symlink_metadata(model.with_file_name(format!("{name}.{extension}"))).is_err() {
            reserved.insert(key);
            return name;
        }
        suffix += 1;
    }
}

pub(crate) fn plan(model: &Path, format: Format, files: &mut TextureFiles) -> io::Result<Option<PathBuf>> {
    let filename = model
        .file_name()
        .ok_or_else(|| io::Error::other("missing model filename"))?
        .to_string_lossy();
    // A user can type an image or material filename in the file dialog.
    // Reject these extensions even if a suffix would otherwise hide the clash.
    if let Some((_, ext)) = filename.trim_end_matches([' ', '.']).rsplit_once('.')
        && (ext.eq_ignore_ascii_case("mtl") || ImageFormat::ALL.iter().any(|f| ext.eq_ignore_ascii_case(f.extension())))
    {
        return Err(io::Error::other("the model cannot use an image or material filename"));
    }
    // A glTF file holds its images: their names stay as they are.
    if format == Format::Gltf {
        return Ok(None);
    }
    let mut reserved = files.names.values().map(|name| name.to_lowercase()).collect();
    for name in files.names.values_mut() {
        *name = available(model, name, &files.extension, &mut reserved);
    }
    if format == Format::Obj {
        let stem = model.file_stem().and_then(|s| s.to_str()).unwrap_or("model");
        let name = available(model, stem, "mtl", &mut HashSet::new());
        return Ok(Some(model.with_file_name(format!("{name}.mtl"))));
    }
    Ok(None)
}

/// Publish the completed bytes without a replacing rename. On volumes
/// without hard links, create the destination exclusively and finish it
/// before allowing the model to reference it.
pub(crate) fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temp = path.with_file_name(format!(".aurora-{}.tmp", uuid::Uuid::new_v4()));
    let mut file = File::create_new(&temp)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        match fs::hard_link(&temp, path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(e),
            Err(_) => {
                let mut out = File::create_new(path)?;
                let saved = out.write_all(bytes).and_then(|()| out.sync_all());
                drop(out);
                if saved.is_err() {
                    let _ = fs::remove_file(path);
                }
                saved
            }
        }
    })();
    let _ = fs::remove_file(temp);
    result?;
    #[cfg(unix)]
    if let Some(parent) = path.parent()
        && let Ok(dir) = File::open(parent)
    {
        let _ = dir.sync_all();
    }
    crate::disk_io::written(crate::disk_io::Origin::Other, bytes.len());
    Ok(())
}

#[test]
fn a_file_created_after_planning_cannot_be_replaced() {
    let id = uuid::Uuid::new_v4();
    let dir = std::env::temp_dir().join(format!("aurora-sidecar-{id}"));
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("wood.png"), "prior").unwrap();
    let sibling = uuid::Uuid::new_v4();
    let mut files = TextureFiles::new([(id, "wood".into()), (sibling, "wood_2".into())], ImageFormat::Png);
    plan(&dir.join("model.dae"), Format::Collada, &mut files).unwrap();
    assert_eq!(files.names[&sibling], "wood_2");
    assert_eq!(files.names[&id], "wood_3");
    let path = dir.join("wood_3.png");
    fs::write(&path, "concurrent").unwrap();
    assert!(write(&path, b"ours").is_err());
    assert_eq!(fs::read_to_string(path).unwrap(), "concurrent");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
    fs::remove_dir_all(dir).unwrap();
}
