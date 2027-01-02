//! Where a test finds the files of its package: looked up when the test runs.
//! `env!("CARGO_MANIFEST_DIR")` writes the checkout's path into the test
//! executable, so a build cache cannot hand it to another checkout of the same
//! commit, which then compiles the tests again. Test code only, shared by the
//! crates through `#[path]`; `test_paths_guard.rs` (aurora-viewer) keeps the
//! macro from coming back.

use std::path::{Path, PathBuf};

/// The folder of the package under test. Panics when there is none to be
/// found: a test must not carry on against another folder (the unit tests'
/// settings live below it).
pub(crate) fn package_dir() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let named = std::env::var_os("CARGO_MANIFEST_DIR").map(PathBuf::from);
        let starts = [std::env::current_dir().ok(), std::env::current_exe().ok()];
        find(
            env!("CARGO_PKG_NAME"),
            named,
            starts.iter().flatten().map(PathBuf::as_path),
            |file| file.is_file(),
        )
        .unwrap_or_else(|| {
            panic!(
                "no folder of {} found: run the test with `cargo test`, or from inside its checkout",
                env!("CARGO_PKG_NAME")
            )
        })
    })
    .clone()
}

/// `named` (what `cargo test` sets for the process it starts) when it is this
/// package's folder, else the first `crates/<package>` above one of `starts`.
/// The working directory goes before the executable: `target` may be a link to
/// a folder outside the checkout.
pub(crate) fn find<'a>(
    package: &str,
    named: Option<PathBuf>,
    starts: impl IntoIterator<Item = &'a Path>,
    is_file: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let holds = |dir: &PathBuf| dir.file_name().is_some_and(|name| name == package) && is_file(&dir.join("Cargo.toml"));
    named.filter(holds).or_else(|| {
        starts
            .into_iter()
            .flat_map(Path::ancestors)
            .map(|dir| dir.join("crates").join(package))
            .find(holds)
    })
}
