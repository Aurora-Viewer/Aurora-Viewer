//! Freedoom, the free game files (levels, pictures, sounds) that DOOM's free
//! engine plays (`aurora-doom`): https://freedoom.github.io, under a BSD
//! licence. Nothing of it is in the viewer: its own project's published
//! archive is downloaded once the user agreed, kept only when it is that
//! exact archive, and its two games are put in place with their licence.
//!
//! Aurora's own: no other viewer has it.

use crate::{
    Cancel, Failure, Progress,
    feed::Source,
    install::validate_tree,
    package::{Fetch, failure, parse_sha256, unpack_zip},
};
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// Version 0.13.0, with the size and the SHA-256 its project published
/// (`freedoom-0.13.0-CHECKSUM` of the same release).
const URL: &str = "https://github.com/freedoom/freedoom/releases/download/v0.13.0/freedoom-0.13.0.zip";
pub const SIZE: u64 = 24_143_781;
const SHA256: &str = "3f9b264f3e3ce503b4fb7f6bdcb1f419d93c7b546f4df3e874dd878db9688f59";
/// The folder in the archive.
const FOLDER: &str = "freedoom-0.13.0";
/// The two games: each gets a folder of its name, with its licence files.
pub const GAMES: [&str; 2] = ["freedoom1", "freedoom2"];
const LICENCES: [&str; 2] = ["COPYING.txt", "CREDITS.txt"];

/// Download and extraction happen here; dropped, it leaves nothing behind.
struct Stage(PathBuf);

impl Drop for Stage {
    fn drop(&mut self) {
        if validate_tree(&self.0).is_ok()
            && let Err(e) = fs::remove_dir_all(&self.0)
        {
            log::warn!("freedoom staging cleanup: {e}");
        }
    }
}

/// Downloads Freedoom and puts its games under `root`, as
/// `freedoom1/freedoom1.wad` and `freedoom2/freedoom2.wad`.
pub async fn install(
    root: &Path,
    cancel: &Cancel,
    progress: impl Fn(Progress) + Send + Sync + 'static,
) -> std::result::Result<(), Failure> {
    let source = Source::default();
    let sha256 = parse_sha256(SHA256).map_err(|e| failure(Failure::Unsupported, e))?;
    prune(root);
    let stage = Stage(root.join(format!(".staging-{}", uuid::Uuid::new_v4())));
    fs::create_dir_all(&stage.0).map_err(|e| failure(Failure::Filesystem, e.into()))?;
    let client = source.client().map_err(|e| failure(Failure::Network, e))?;
    let archive = stage.0.join("download.zip");
    let fetch = Fetch {
        url: URL,
        size: SIZE,
        sha256,
    };
    fetch.to_file(&source, &client, &archive, cancel, &progress).await?;
    let (root, cancel) = (root.to_path_buf(), cancel.clone());
    tokio::task::spawn_blocking(move || -> Result<()> {
        let unpacked = stage.0.join("unpacked");
        unpack_zip(&archive, &unpacked, FOLDER, &cancel)?;
        place(&unpacked, &root)
    })
    .await
    .map_err(|e| failure(Failure::Package, e.into()))?
    .map_err(|e| failure(Failure::Package, e))
}

/// Removes what a viewer that ended in the middle of a download left. One of
/// the last hour may be another viewer's, still at work.
fn prune(root: &Path) {
    let Ok(entries) = fs::read_dir(root) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|at| at.elapsed().is_ok_and(|age| age.as_secs() > 3600));
        if old && entry.file_name().to_string_lossy().starts_with(".staging-") {
            drop(Stage(path));
        }
    }
}

/// Puts the unpacked games in place. The folder of a game may hold saved
/// games already: only its own files are written.
fn place(unpacked: &Path, root: &Path) -> Result<()> {
    for game in GAMES {
        let file = format!("{game}.wad");
        ensure!(unpacked.join(&file).is_file(), "{file} missing");
        let folder = root.join(game);
        fs::create_dir_all(&folder)?;
        for licence in LICENCES {
            fs::copy(unpacked.join(licence), folder.join(licence)).with_context(|| format!("{licence} missing"))?;
        }
        // last: a game file in place is a game complete with its licence
        fs::rename(unpacked.join(&file), folder.join(&file)).context("cannot put the game in place")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_games_are_placed_with_their_licence_and_keep_the_saved_games() {
        let root = std::env::temp_dir().join(format!("aurora-freedoom-{}", uuid::Uuid::new_v4()));
        let unpacked = root.join("unpacked");
        fs::create_dir_all(&unpacked).expect("fixture");
        fs::create_dir_all(root.join("freedoom1/.savegame")).expect("fixture");
        fs::write(root.join("freedoom1/.savegame/doomsav0.dsg"), "kept").expect("fixture");
        fs::write(unpacked.join("freedoom1.wad"), "one").expect("fixture");
        fs::write(unpacked.join("COPYING.txt"), "licence").expect("fixture");
        fs::write(unpacked.join("CREDITS.txt"), "credits").expect("fixture");
        assert!(place(&unpacked, &root).is_err(), "half an archive");
        fs::write(unpacked.join("freedoom1.wad"), "one").expect("fixture");
        fs::write(unpacked.join("freedoom2.wad"), "two").expect("fixture");
        place(&unpacked, &root).expect("placed");
        assert_eq!(fs::read_to_string(root.join("freedoom2/freedoom2.wad")).expect("game"), "two");
        assert!(root.join("freedoom2/COPYING.txt").is_file());
        assert_eq!(
            fs::read_to_string(root.join("freedoom1/.savegame/doomsav0.dsg")).expect("save"),
            "kept"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_archive_comes_from_its_project_over_https() {
        assert!(Source::default().validate_url(URL).is_ok());
        assert!(parse_sha256(SHA256).is_ok());
        assert!(URL.ends_with(&format!("{FOLDER}.zip")));
    }
}
