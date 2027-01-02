//! No test bakes the checkout's path into its executable (`test_paths.rs`
//! says why). A package's build script is left out: it runs in the checkout it
//! builds.

use std::path::{Path, PathBuf};

fn sources(folder: &Path, files: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).expect("a source folder").flatten() {
        let path = entry.path();
        if path.is_dir() {
            sources(&path, files);
        } else if path.extension().is_some_and(|e| e == "rs") && !is_build_script(&path) {
            files.push(path);
        }
    }
}

/// A `build.rs` beside a manifest. A module or test of that name is code like
/// any other.
fn is_build_script(file: &Path) -> bool {
    file.file_name().is_some_and(|n| n == "build.rs") && file.with_file_name("Cargo.toml").is_file()
}

/// Whether the code of `source`, whole-line comments aside, reads the package's folder at
/// compile time, however the call is split over lines.
fn bakes_the_path(source: &str) -> bool {
    let code: String = source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .flat_map(str::chars)
        .filter(|c| !c.is_whitespace())
        .collect();
    // split, so that this file does not match itself
    code.contains(concat!("env!(\"CARGO_", "MANIFEST_DIR\""))
}

#[test]
fn no_test_bakes_the_checkouts_path() {
    let crates = crate::test_paths::package_dir().join("..");
    let mut files = Vec::new();
    sources(&crates, &mut files);
    assert!(files.len() > 500, "only {} files scanned", files.len());
    let found: Vec<String> = files
        .iter()
        .filter(|file| std::fs::read_to_string(file).is_ok_and(|source| bakes_the_path(&source)))
        .map(|file| file.display().to_string())
        .collect();
    assert!(
        found.is_empty(),
        "use test_paths::package_dir(), not env! on the package's folder: {found:#?}"
    );
}

#[test]
fn the_guard_sees_a_split_call_and_skips_comments() {
    let call = concat!("env!(\n    \"CARGO_", "MANIFEST_DIR\"\n)");
    assert!(bakes_the_path(call));
    assert!(bakes_the_path(&format!("option_{call}")));
    assert!(!bakes_the_path(concat!("/// Not `env!(\"CARGO_", "MANIFEST_DIR\")`.")));
}

#[test]
fn a_package_folder_is_found_from_the_name_cargo_gives_or_from_above_a_start() {
    use crate::test_paths::find;
    let [here, there] = ["a", "b"].map(|checkout| Path::new(checkout).join("crates").join("pkg"));
    let other = Path::new("a").join("crates").join("other");
    let starts = [Path::new("a").join("deeper"), Path::new("b").join("target")];
    let starts = || starts.iter().map(PathBuf::as_path);
    // the manifests that exist: none below `a/deeper`, so the walk goes up
    let real = |file: &Path| [&here, &there, &other].iter().any(|dir| dir.join("Cargo.toml") == file);
    assert_eq!(find("pkg", Some(there.clone()), starts(), real), Some(there.clone()));
    // another package's folder is not taken, and the first start wins
    assert_eq!(find("pkg", Some(other.clone()), starts(), real), Some(here.clone()));
    let only_there = |file: &Path| file == there.join("Cargo.toml");
    assert_eq!(find("pkg", None, starts(), only_there), Some(there.clone()));
    assert_eq!(find("pkg", None, starts(), |_: &Path| false), None);
}
