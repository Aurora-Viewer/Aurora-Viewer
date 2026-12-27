//! Development builds only (`dev`, `ci`, `debugging`): the renderer's WGSL
//! read again from the source checkout while the viewer runs, so a shader
//! change is seen without a restart and a new login (Dev Toolbox T2,
//! `AURORA_SHADER_RELOAD`, docs/TESTING.md).
//!
//! A request ([`request`]) is taken by every backend at its next frame
//! (`Backend::poll_shader_reload`): on its pipeline worker it reads the
//! files once ([`load`]), has naga check every module made from them
//! ([`validate`]), then compiles the scene's pipelines for the samples,
//! G-buffer and soft shadows it draws with, the impostors' and the water's, and
//! swaps them in at a later frame. A file that does not validate changes
//! nothing: the error is logged with naga's report, the old pipelines stay,
//! and [`take_outcome`] gives the interface a short notice.
//!
//! A published build never reads the checkout this way: the viewer tells
//! this module its profile at start ([`set_development_build`]); without
//! it, [`request`] does nothing and `AURORA_SHADER_RELOAD` is not read.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// The files a reload reads, with the copy baked into the build: the scene
/// (common + shadow plane + softbox shadow + spectrum, object, env) and the
/// water (simulation, caustics, swept wake). The other shaders keep their
/// baked copy, the soft shadows' mask too: it shows an edit of
/// shadow_plane.wgsl after a build only (`AURORA_SOFT_SHADOWS=0` leaves it
/// out). A function, not a const table, so `env` is the one copy
/// `crate::env_wgsl()` reads.
fn files() -> [(&'static str, &'static str); 9] {
    [
        ("common.wgsl", crate::common_wgsl()),
        ("shadow_plane.wgsl", crate::shadow_plane_wgsl()),
        ("softbox_shadow.wgsl", crate::softbox_shadow_wgsl()),
        ("water_spectrum.wgsl", crate::water_spectrum_wgsl()),
        ("object.wgsl", crate::object_wgsl()),
        ("env.wgsl", crate::env_wgsl()),
        ("water_sim.wgsl", include_str!("shaders/water_sim.wgsl")),
        ("water_caustics.wgsl", include_str!("shaders/water_caustics.wgsl")),
        ("water_wake.wgsl", include_str!("shaders/water_wake.wgsl")),
    ]
}

static DEVELOPMENT: AtomicBool = AtomicBool::new(false);
/// The reloadable shaders come from the checkout, not from the build:
/// `AURORA_SHADER_RELOAD` at start, or once a reload validated (a refused
/// one leaves the baked copy, which nothing checked would replace).
static FROM_CHECKOUT: AtomicBool = AtomicBool::new(false);
/// `AURORA_SHADER_RELOAD=watch`: a saved file asks for a reload.
static WATCH: AtomicBool = AtomicBool::new(false);
/// Reloads asked for so far; each backend keeps the last one it took.
static GENERATION: AtomicU64 = AtomicU64::new(0);
/// The newest of them whose files validated: what a backend made now draws.
static PROMOTED: AtomicU64 = AtomicU64::new(0);

/// The checkout's text of the last reload that validated: what any module
/// made later reads (a settings change, the stochastic transparency turned
/// on), so that it draws like the rest.
static VALIDATED: parking_lot::Mutex<Option<HashMap<&'static str, Arc<str>>>> = parking_lot::Mutex::new(None);
/// A module was made from the baked copy because a checkout file could not
/// be read, or a reload could not read one: the next complete look of
/// `watch` then asks for a reload, three times at most until a file is saved
/// ([`Looks::asks`]). That look alone clears it: a reload that validates in
/// one backend says nothing of another (a VR eye, a second view) that could
/// not read its files.
static FELL_BACK: AtomicBool = AtomicBool::new(false);
/// What the interface has not shown yet.
static OUTCOME: parking_lot::Mutex<Option<Outcome>> = parking_lot::Mutex::new(None);

thread_local! {
    /// The files a reload checks and compiles on this worker thread.
    static CANDIDATE: std::cell::RefCell<Option<HashMap<&'static str, Arc<str>>>> = const { std::cell::RefCell::new(None) };
}

/// The folder of the shaders in the checkout this viewer was built from,
/// found at run time: above the package `cargo run` names in the
/// environment (`CARGO_MANIFEST_DIR`, read when the viewer starts, so the
/// checkout that ran it even when two checkouts share a `target`), else
/// above the executable (`<checkout>/target/<profile>/`), else above the
/// working directory. Not `env!("CARGO_MANIFEST_DIR")`: a path baked into
/// this crate would make each checkout compile it again, and a build cache
/// could not share it between two checkouts of the same commit. None when
/// none of them leads to a checkout: the reload then has nothing to read.
/// The checkout alone is settled once: its folder may be missing now and
/// restored later, which the next look of `watch` or T2 then reads.
fn folder() -> Option<&'static std::path::Path> {
    static FOLDER: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    FOLDER
        .get_or_init(|| {
            let starts = [cargo_run_package(), std::env::current_exe().ok(), std::env::current_dir().ok()];
            find_checkout(starts.iter().flatten().map(std::path::PathBuf::as_path), std::path::Path::is_file)
        })
        .as_deref()
}

/// Why a reload read nothing, in the log and in the interface's notice.
const NO_CHECKOUT: &str = "no source checkout for this build";

/// A file of the checkout's shader folder.
fn checkout_file(file: &str) -> std::io::Result<std::path::PathBuf> {
    folder()
        .map(|dir| dir.join(file))
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, NO_CHECKOUT))
}

/// The shader folder the offline demo's `AURORA_DEMO_WATER_SHADERS=1` reads:
/// only the checkout the viewer was built in (the one `cargo run` names,
/// else the one above the executable), never one the working directory
/// happens to be in. None (the demo keeps its baked shaders) when neither
/// leads to a checkout. Logged once either way, so a shader A/B run states
/// what it drew with.
pub(crate) fn demo_folder() -> Option<&'static std::path::Path> {
    static FOLDER: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    FOLDER
        .get_or_init(|| {
            let starts = [cargo_run_package(), std::env::current_exe().ok()];
            let found = find_checkout(starts.iter().flatten().map(std::path::PathBuf::as_path), std::path::Path::is_file);
            match &found {
                Some(dir) if dir.is_dir() => log::info!("demo water shaders: WGSL from {}", dir.display()),
                Some(dir) => log::warn!("demo water shaders: {} is missing; using baked source", dir.display()),
                None => log::warn!("demo water shaders: {NO_CHECKOUT}; using baked source"),
            }
            found
        })
        .as_deref()
}

/// The package folder `cargo run` (and `cargo test`) gives the program it
/// starts, read from the environment at run time.
fn cargo_run_package() -> Option<std::path::PathBuf> {
    std::env::var_os("CARGO_MANIFEST_DIR").map(std::path::PathBuf::from)
}

/// The shaders' folder inside a checkout.
const SHADERS: &str = "crates/aurora-render/src/shaders";

/// The file that marks a checkout of this repository.
const CHECKOUT_MARK: &str = "crates/aurora-viewer/Cargo.toml";

/// Where the shaders are in the nearest checkout above the first of `starts`
/// that has one, or None. The nearest only, even when that folder is missing:
/// a checkout nested in another (a task's folder inside the main repository)
/// never reads the outer one's shaders. Paths are joined part by part so that
/// the one logged uses one kind of separator.
fn find_checkout<'a>(
    starts: impl IntoIterator<Item = &'a std::path::Path>,
    is_file: impl Fn(&std::path::Path) -> bool,
) -> Option<std::path::PathBuf> {
    let join = |dir: &std::path::Path, rel: &str| rel.split('/').fold(dir.to_path_buf(), |path, part| path.join(part));
    let checkout = starts
        .into_iter()
        .find_map(|start| start.ancestors().find(|dir| is_file(&join(dir, CHECKOUT_MARK))))?;
    Some(join(checkout, SHADERS))
}

/// What `AURORA_SHADER_RELOAD` asks for: (read the checkout from the start,
/// watch the files).
fn mode_from(value: Option<&str>) -> (bool, bool) {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("1" | "on" | "true" | "yes") => (true, false),
        Some("watch") => (true, true),
        _ => (false, false),
    }
}

/// Tells the reload the viewer's build profile, at start: only a
/// development build reloads, and reads `AURORA_SHADER_RELOAD`.
pub fn set_development_build(on: bool) {
    DEVELOPMENT.store(on, Ordering::Relaxed);
    if !on {
        return;
    }
    let (checkout, watch) = mode_from(std::env::var("AURORA_SHADER_RELOAD").ok().as_deref());
    if !checkout {
        return;
    }
    // (without a checkout the baked shaders stay, and nothing is watched)
    let Some(dir) = folder() else {
        log::warn!("shader reload: {NO_CHECKOUT}; using baked source");
        return;
    };
    FROM_CHECKOUT.store(true, Ordering::Relaxed);
    WATCH.store(watch, Ordering::Relaxed);
    if !dir.is_dir() {
        log::warn!(
            "shader reload: {} is missing; using baked source until it is back and {}",
            dir.display(),
            if watch {
                "the watch sees it"
            } else {
                "T2 is pressed or a module is made again"
            }
        );
        return;
    }
    log::info!(
        "shader reload: WGSL from {}{}",
        dir.display(),
        if watch { ", reloaded when a file is saved" } else { "" }
    );
}

/// Asks every renderer to read its shaders from the checkout again. False
/// (nothing asked) in a published build.
pub fn request() -> bool {
    if !DEVELOPMENT.load(Ordering::Relaxed) {
        return false;
    }
    let generation = GENERATION.fetch_add(1, Ordering::Relaxed) + 1;
    match folder() {
        Some(dir) => log::info!("shader reload {generation}: asked for, from {}", dir.display()),
        None => log::warn!("shader reload {generation}: asked for, but {NO_CHECKOUT}"),
    }
    true
}

pub(crate) fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

/// The request whose files a module made now reads (0: none yet).
pub(crate) fn promoted() -> u64 {
    PROMOTED.load(Ordering::Relaxed)
}

/// Whether a module made on this thread now reads the reloadable files
/// from the checkout: a reload's worker, or once one validated.
pub(crate) fn active() -> bool {
    FROM_CHECKOUT.load(Ordering::Relaxed) || CANDIDATE.with(|c| c.borrow().is_some())
}

/// Whether a reload reads `file` ([`files`]): the others keep their baked
/// copy (outside the demo's `AURORA_DEMO_WATER_SHADERS`).
pub(crate) fn reloadable(file: &str) -> bool {
    files().iter().any(|(name, _)| *name == file)
}

/// A file's text as the next module made on this thread takes it: a
/// reload's own (on its worker), else the last that validated, else the
/// checkout's as it is now.
pub(crate) fn read(file: &str) -> std::io::Result<Arc<str>> {
    if let Some(text) = CANDIDATE.with(|c| c.borrow().as_ref().and_then(|m| m.get(file).cloned())) {
        return Ok(text);
    }
    if let Some(text) = VALIDATED.lock().as_ref().and_then(|m| m.get(file).cloned()) {
        return Ok(text);
    }
    let text = checkout_file(file).and_then(std::fs::read_to_string).map(Arc::from);
    // (the caller then keeps the baked copy)
    if text.is_err() {
        FELL_BACK.store(true, Ordering::Relaxed);
    }
    text
}

/// The files of one reload, read once: what it checks is what it compiles,
/// even when a file is saved again meanwhile.
pub(crate) struct Candidate {
    texts: HashMap<&'static str, Arc<str>>,
    /// The files that differ from what the renderer drew with before.
    pub changed: Vec<&'static str>,
}

/// Why a reload changed nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// `object.wgsl:812` when the error's line was found in one file.
    pub place: Option<String>,
    /// naga's (or wgpu's) message, on one line.
    pub message: String,
}

impl Failure {
    /// This build has no source checkout to read. The interface says it in
    /// the user's language; the other failures are diagnostics.
    pub fn no_checkout(&self) -> bool {
        self.place.is_none() && self.message == NO_CHECKOUT
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.place {
            Some(place) => write!(f, "{place}: {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

/// Reads every file of [`files`] from the checkout.
pub(crate) fn load() -> Result<Candidate, Failure> {
    // (no file to name: there is no checkout)
    if folder().is_none() {
        return Err(Failure {
            place: None,
            message: NO_CHECKOUT.to_string(),
        });
    }
    let before = VALIDATED.lock().clone();
    let mut texts = HashMap::new();
    let mut changed = Vec::new();
    for &(file, baked) in &files() {
        let text: Arc<str> = checkout_file(file)
            .and_then(std::fs::read_to_string)
            .map_err(|e| {
                // (the look that asked for this one took its times already)
                FELL_BACK.store(true, Ordering::Relaxed);
                Failure {
                    place: Some(file.to_string()),
                    message: e.to_string(),
                }
            })?
            .into();
        let old = before.as_ref().and_then(|m| m.get(file).cloned());
        if old.as_deref().unwrap_or(baked) != &*text {
            changed.push(file);
        }
        texts.insert(file, text);
    }
    Ok(Candidate { texts, changed })
}

/// Runs `f` with this thread's modules made from `candidate`.
pub(crate) fn with_candidate<T>(candidate: &Candidate, f: impl FnOnce() -> T) -> T {
    let old = CANDIDATE.with(|c| c.replace(Some(candidate.texts.clone())));
    let out = f();
    CANDIDATE.with(|c| *c.borrow_mut() = old);
    out
}

/// The candidate's files become the ones every later module reads, unless
/// another backend's reload of a newer request came first.
pub(crate) fn promote(candidate: &Candidate, generation: u64) {
    let mut validated = VALIDATED.lock();
    if PROMOTED.fetch_max(generation, Ordering::Relaxed) > generation {
        return;
    }
    *validated = Some(candidate.texts.clone());
    FROM_CHECKOUT.store(true, Ordering::Relaxed);
}

/// Has naga parse and validate a module made from the candidate (`label`
/// for the log). The whole report goes to the log; the [`Failure`] keeps
/// its first line and the file and line it points at.
pub(crate) fn validate(label: &str, source: &str, candidate: &Candidate) -> Result<(), Failure> {
    let (message, location, report) = match naga::front::wgsl::parse_str(source) {
        Err(e) => (e.message().to_string(), e.location(source), e.emit_to_string(source)),
        Ok(module) => {
            let flags = naga::valid::ValidationFlags::all();
            match naga::valid::Validator::new(flags, naga::valid::Capabilities::all()).validate(&module) {
                Ok(_) => return Ok(()),
                Err(e) => (chain(&e), e.location(source), e.emit_to_string(source)),
            }
        }
    };
    log::error!("shader reload: the {label} module does not validate:\n{report}");
    let place = location.and_then(|l| place_of(source, l.line_number as usize, &candidate.texts));
    Err(Failure { place, message })
}

/// A refusal of the device (wgpu's report: a title, "Caused by:", then a
/// cause a line, deeper and deeper) as a [`Failure`] on one line: the call
/// and its label, then the two deepest causes.
pub(crate) fn device_failure(report: &str) -> Failure {
    let lines: Vec<&str> = report
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && *l != "Caused by:")
        .collect();
    let call = lines.iter().find(|l| l.starts_with("In ")).map(|l| l.trim_start_matches("In "));
    let deepest = lines.iter().rev().take(2).rev().copied().collect::<Vec<_>>().join(": ");
    let message = match call {
        Some(call) if !deepest.contains(call) => format!("{call}: {deepest}"),
        _ => deepest,
    };
    Failure { place: None, message }
}

/// An error and its causes, on one line.
fn chain(e: &dyn std::error::Error) -> String {
    let mut text = e.to_string();
    let mut cause = e.source();
    while let Some(c) = cause {
        text.push_str(": ");
        text.push_str(&c.to_string());
        cause = c.source();
    }
    text
}

/// Where line `line` (1-based) of an assembled module comes from: the
/// module is several files put together and rewritten (attributes taken
/// out, passes left out), so the line is looked for by its text, in the
/// one file that has it.
fn place_of(source: &str, line: usize, files: &HashMap<&'static str, Arc<str>>) -> Option<String> {
    let wanted = source.lines().nth(line.checked_sub(1)?)?.trim();
    if wanted.is_empty() {
        return None;
    }
    let mut found = None;
    for &(file, _) in &crate::shader_reload::files() {
        let Some(text) = files.get(file) else { continue };
        for (n, l) in text.lines().enumerate() {
            if l.trim() == wanted {
                if found.is_some() {
                    // (the same line in two places: no guess)
                    return None;
                }
                found = Some(format!("{file}:{}", n + 1));
            }
        }
    }
    found
}

/// What a reload did, for the interface's notice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The pipelines were swapped: the files that changed, and how long
    /// the compile took.
    Reloaded { changed: Vec<String>, ms: u64 },
    /// Nothing changed: the old pipelines stay.
    Failed(Failure),
}

/// A backend's reload ended. The first word of a request is kept (the VR
/// eyes and a second view reload too, from the same files).
pub(crate) fn report(generation: u64, outcome: Outcome) {
    static REPORTED: AtomicU64 = AtomicU64::new(0);
    if REPORTED.fetch_max(generation, Ordering::Relaxed) >= generation {
        return;
    }
    *OUTCOME.lock() = Some(outcome);
}

/// The last reload's outcome, once.
pub fn take_outcome() -> Option<Outcome> {
    OUTCOME.lock().take()
}

/// `AURORA_SHADER_RELOAD=watch`: asks for a reload when a file of
/// [`files`] was saved since the last look (twice a second at most, from
/// any backend's frame).
pub(crate) fn watch_tick() {
    if !WATCH.load(Ordering::Relaxed) {
        return;
    }
    static LAST: parking_lot::Mutex<Looks> = parking_lot::Mutex::new(Looks::NONE);
    let mut last = LAST.lock();
    if last.at.is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(500)) {
        return;
    }
    let Some(dir) = folder() else { return };
    // every look counts for the throttle, one that misses a file included
    last.at = Some(std::time::Instant::now());
    let times: Option<Vec<_>> = files()
        .iter()
        .map(|(file, _)| std::fs::metadata(dir.join(file)).and_then(|m| m.modified()).ok())
        .collect();
    // (a file being replaced is missing for a moment: the next look, half a
    // second later, has it)
    let Some(times) = times else { return };
    let asks = last.asks(times, FELL_BACK.swap(false, Ordering::Relaxed));
    drop(last);
    if asks {
        request();
    }
}

/// What `watch` has seen of the files.
struct Looks {
    /// When they were last looked at.
    at: Option<std::time::Instant>,
    /// Their times at the last look that found them all.
    times: Option<Vec<std::time::SystemTime>>,
    /// Reloads asked for since a file was last saved because one could not
    /// be read.
    retries: u32,
}

impl Looks {
    const NONE: Looks = Looks {
        at: None,
        times: None,
        retries: 0,
    };

    /// Whether a complete look, with these `times`, asks for a reload: a file
    /// saved since the last one, or a file that could not be read since
    /// ([`FELL_BACK`]). A first look after a start that read every file asks
    /// for nothing: a file saved while the start compiled is seen at its next
    /// save, or with T2. A file held for a moment
    /// by the editor saving it is read at the next look, but one that stays
    /// unreadable must not say so in the chat twice a second: three tries,
    /// until a file is saved.
    fn asks(&mut self, times: Vec<std::time::SystemTime>, fell_back: bool) -> bool {
        let saved = self.times.as_ref().is_some_and(|before| *before != times);
        self.times = Some(times);
        if saved {
            self.retries = 0;
            return true;
        }
        if !fell_back || self.retries >= 3 {
            return false;
        }
        self.retries += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_variable_reads_the_checkout_or_watches_it() {
        assert_eq!(mode_from(None), (false, false));
        assert_eq!(mode_from(Some("0")), (false, false));
        assert_eq!(mode_from(Some("1")), (true, false));
        assert_eq!(mode_from(Some(" Watch ")), (true, true));
    }

    /// A stand-in file system where only these checkouts have their mark.
    fn marks<'a>(checkouts: &'a [&str]) -> impl Fn(&std::path::Path) -> bool + 'a {
        move |path| checkouts.iter().any(|co| path == std::path::Path::new(co).join(CHECKOUT_MARK))
    }

    #[test]
    fn the_checkout_is_found_above_the_executable_or_the_working_directory() {
        use std::path::Path;
        let shaders = Path::new("/co/crates/aurora-render/src/shaders");
        let one = marks(&["/co"]);
        let exe = Path::new("/co/target/debug/aurora-viewer.exe");
        assert_eq!(find_checkout([exe], &one).as_deref(), Some(shaders));
        // an executable outside the checkout: the working directory decides (reload)
        let elsewhere = Path::new("/apps/aurora-viewer.exe");
        let package = Path::new("/co/crates/aurora-render");
        assert_eq!(find_checkout([elsewhere, package], &one).as_deref(), Some(shaders));
        // the demo looks above the executable alone: nothing, so baked shaders
        assert_eq!(find_checkout([elsewhere], &one), None);
        // two checkouts sharing one target: the package `cargo run` names wins
        let other = Path::new("/other/crates/aurora-render/src/shaders");
        let run_from = Path::new("/other/crates/aurora-viewer");
        assert_eq!(find_checkout([run_from, exe], marks(&["/co", "/other"])).as_deref(), Some(other));
    }

    #[test]
    fn a_nested_checkout_never_reads_the_outer_one_s_shaders() {
        use std::path::Path;
        let exe = Path::new("/outer/work/task/target/debug/aurora-viewer.exe");
        // the inner checkout's folder, whether it is there now or not
        let inner = Path::new("/outer/work/task/crates/aurora-render/src/shaders");
        assert_eq!(find_checkout([exe], marks(&["/outer", "/outer/work/task"])).as_deref(), Some(inner));
        // a folder that is no checkout (no mark) is passed over
        let outer = Path::new("/outer/crates/aurora-render/src/shaders");
        assert_eq!(find_checkout([exe], marks(&["/outer"])).as_deref(), Some(outer));
    }

    #[test]
    fn watch_reloads_a_saved_file_or_a_module_that_fell_back() {
        let t = |s: u64| std::time::UNIX_EPOCH + std::time::Duration::from_secs(s);
        // first complete look: nothing, unless a module kept its baked copy
        let mut looks = Looks::NONE;
        assert!(!looks.asks(vec![t(1), t(2)], false));
        let mut looks = Looks::NONE;
        assert!(looks.asks(vec![t(1), t(2)], true));
        // later looks: a saved file, or a module made since from its baked copy
        assert!(!looks.asks(vec![t(1), t(2)], false));
        assert!(looks.asks(vec![t(1), t(2)], true));
        assert!(looks.asks(vec![t(1), t(3)], false));
        assert!(!looks.asks(vec![t(1), t(3)], false));
    }

    #[test]
    fn a_file_that_stays_unreadable_is_not_tried_for_ever() {
        let t = |s: u64| std::time::UNIX_EPOCH + std::time::Duration::from_secs(s);
        let mut looks = Looks::NONE;
        assert!(!looks.asks(vec![t(1)], false));
        // each reload fails to read it: three tries, then silence
        assert_eq!([(); 5].map(|()| looks.asks(vec![t(1)], true)), [true, true, true, false, false]);
        // a save is tried afresh, and again when that reload meets the lock
        assert!(looks.asks(vec![t(2)], false));
        assert!(looks.asks(vec![t(2)], true));
    }

    #[test]
    fn the_baked_files_are_the_checkout_s() {
        // the build bakes the checkout: a reload of an untouched tree changes nothing
        let candidate = load().expect("the shaders are in the checkout");
        assert!(candidate.changed.is_empty(), "{:?}", candidate.changed);
    }

    #[test]
    fn an_error_is_placed_in_its_file() {
        let mut texts = HashMap::new();
        texts.insert("object.wgsl", Arc::from("fn a() {}\nfn broken( {\n"));
        texts.insert("env.wgsl", Arc::from("fn b() {}\n"));
        let candidate = Candidate {
            texts,
            changed: Vec::new(),
        };
        let source = "fn b() {}\nfn a() {}\nfn broken( {\n";
        let failure = validate("test", source, &candidate).expect_err("a broken module");
        assert_eq!(failure.place.as_deref(), Some("object.wgsl:2"));
        assert!(!failure.message.is_empty());
    }

    #[test]
    fn a_line_found_twice_is_not_placed() {
        let mut texts = HashMap::new();
        texts.insert("object.wgsl", Arc::from("let x = 1;\n"));
        texts.insert("env.wgsl", Arc::from("let x = 1;\n"));
        assert_eq!(place_of("let x = 1;", 1, &texts), None);
    }

    #[test]
    fn a_device_refusal_keeps_its_label_and_deepest_causes() {
        let report = "Validation Error\n\nCaused by:\n  In Device::create_render_pipeline, label = 'sky'\n    Error matching ShaderStages(FRAGMENT) shader requirements against the pipeline\n      Shader global ResourceBinding { group: 1, binding: 9 } is not available in the pipeline layout\n        Binding is missing from the pipeline layout\n";
        assert_eq!(
            device_failure(report).message,
            "Device::create_render_pipeline, label = 'sky': Shader global ResourceBinding { group: 1, binding: 9 } is not available in the pipeline layout: Binding is missing from the pipeline layout"
        );
        assert_eq!(device_failure("Out of memory").message, "Out of memory");
    }

    #[test]
    fn only_the_listed_files_reload() {
        assert!(reloadable("object.wgsl"));
        assert!(reloadable("water_wake.wgsl"));
        assert!(!reloadable("clouds.wgsl"));
        assert!(!reloadable("oit_stochastic.wgsl"));
    }

    #[test]
    fn a_valid_module_passes() {
        let candidate = Candidate {
            texts: HashMap::new(),
            changed: Vec::new(),
        };
        assert_eq!(validate("test", "fn a() -> f32 { return 1.0; }", &candidate), Ok(()));
    }
}
