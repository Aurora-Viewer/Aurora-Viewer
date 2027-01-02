//! GPU allocations that can fail, and wgpu errors that must not flood the
//! log.
//!
//! When video memory runs out (other programs on the card, several viewers
//! at once) wgpu does not refuse `create_buffer`: it hands back an invalid
//! buffer, and the failure itself may never reach the error handler (a
//! failed allocation the driver reports as unexpected is filed as a lost
//! device, which wgpu keeps silent). Installed in place of a working buffer,
//! that invalid one failed every write of every frame after it: millions
//! of "Buffer with 'vertex arena' label is invalid" a minute, and nothing
//! drawn. The growth sites go through [`try_buffer`] / [`try_texture`]
//! instead: on failure they keep the buffer they had, say so once, and try
//! again later ([`Backoff`]) or smaller.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// A buffer, or why it could not be made (the device is out of memory, or
/// the buffer came back invalid).
pub fn try_buffer(device: &wgpu::Device, desc: &wgpu::BufferDescriptor) -> Result<wgpu::Buffer, String> {
    if let Some(e) = injected_failure(desc.size) {
        return Err(e);
    }
    let oom = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let invalid = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let buffer = device.create_buffer(desc);
    probe(device, &buffer);
    let invalid = pollster::block_on(invalid.pop());
    let oom = pollster::block_on(oom.pop());
    refused(oom, invalid).map(|()| buffer)
}

/// Why [`try_made`] was refused.
pub struct MadeRefused {
    /// wgpu's reason, or `AURORA_GPU_OOM`'s.
    pub reason: String,
    /// The memory refused it, so it may be made later; otherwise the
    /// device will never take it as it is ([`memory_refused`]).
    pub memory: bool,
    /// What the scopes caught, written as the device's handler writes it
    /// ("wgpu error: …", the crash report's `GPU errors` row), for the
    /// caller to log: a full memory refuses hundreds of the interface's
    /// images in one frame, each error naming its own texture, which no
    /// throttle keyed on the line would hold back (ui_textures.rs counts
    /// them).
    pub errors: Vec<String>,
}

/// What `make` asked of the device, or why it was refused: for objects a
/// library makes itself, which cannot go through [`try_buffer`] or
/// [`try_texture`] (egui-wgpu's texture of a whole image, ui_textures.rs).
/// `bytes` is their size, for `AURORA_GPU_OOM` (nothing is made then).
/// What the scopes caught is handed back unlogged ([`MadeRefused::errors`]).
/// Its reason is the memory's when wgpu said so: the invalid view and bind
/// group that follow a refused texture say less.
pub fn try_made(device: &wgpu::Device, bytes: u64, make: impl FnOnce()) -> Result<(), MadeRefused> {
    if let Some(reason) = injected_failure(bytes) {
        return Err(MadeRefused {
            reason,
            memory: true,
            errors: Vec::new(),
        });
    }
    #[cfg(test)]
    let test_refusal = tests::made_refused(bytes);
    #[cfg(not(test))]
    let test_refusal = None;
    if let Some(refused) = test_refusal {
        return Err(refused);
    }
    let oom = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let invalid = device.push_error_scope(wgpu::ErrorFilter::Validation);
    make();
    let invalid = pollster::block_on(invalid.pop());
    let oom = pollster::block_on(oom.pop());
    note_if_memory(oom.as_ref(), invalid.as_ref());
    made_refusal(oom.as_ref(), invalid.as_ref()).map_or(Ok(()), Err)
}

/// What [`try_made`]'s scopes caught, as its refusal.
fn made_refusal(oom: Option<&wgpu::Error>, invalid: Option<&wgpu::Error>) -> Option<MadeRefused> {
    let invalid_text = invalid.map(ToString::to_string);
    let memory = memory_refused(oom.map(|_| ""), invalid_text.as_deref());
    oom.or(invalid).map(|e| MadeRefused {
        reason: reason(&e.to_string()),
        memory,
        errors: oom
            .into_iter()
            .chain(invalid)
            .map(|e| format!("wgpu error: {}", crate::main_thread::error_text(e)))
            .collect(),
    })
}

/// An invalid buffer only shows when it is used: a clear of its first bytes
/// is recorded into an encoder that is finished and dropped, never
/// submitted (nothing reaches the GPU), for the error scope around it to
/// catch a "Buffer … is invalid" (`invalid_buffers_are_seen_and_valid_ones_untouched`).
/// Buffers without COPY_DST are not checked (every growing buffer has it).
fn probe(device: &wgpu::Device, buffer: &wgpu::Buffer) {
    if buffer.usage().contains(wgpu::BufferUsages::COPY_DST) && buffer.size() >= wgpu::COPY_BUFFER_ALIGNMENT {
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("allocation check"),
        });
        enc.clear_buffer(buffer, 0, Some(wgpu::COPY_BUFFER_ALIGNMENT));
        drop(enc.finish());
    }
}

/// A texture and its view, or why they could not be made.
pub fn try_texture(
    device: &wgpu::Device,
    desc: &wgpu::TextureDescriptor,
    view: &wgpu::TextureViewDescriptor,
    bytes: u64,
    integrated: bool,
) -> Result<(wgpu::Texture, wgpu::TextureView), String> {
    try_sized_texture(device, desc, view, bytes, integrated).map(|(texture, view, _)| (texture, view))
}

/// As [`try_texture`], with what it takes on the card: `bytes`, unless the
/// driver has told better.
pub fn try_sized_texture(
    device: &wgpu::Device,
    desc: &wgpu::TextureDescriptor,
    view: &wgpu::TextureViewDescriptor,
    mut bytes: u64,
    integrated: bool,
) -> Result<(wgpu::Texture, wgpu::TextureView, u64), String> {
    if let Some(e) = injected_failure(bytes) {
        return Err(e);
    }
    let oom = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let invalid = device.push_error_scope(wgpu::ErrorFilter::Validation);
    // in memory of its own when it can (dedicated.rs), else carved out of
    // wgpu's blocks, as when the driver refuses it there (the blocks may
    // still have room)
    let texture = match crate::dedicated::texture(device, desc, integrated) {
        Some(Ok((texture, size))) => {
            bytes = size;
            texture
        }
        Some(Err(e)) => {
            log::debug!("texture '{}' in wgpu's memory blocks: {e}", desc.label.unwrap_or("?"));
            device.create_texture(desc)
        }
        None => device.create_texture(desc),
    };
    // (an invalid texture makes its view fail validation)
    let view = texture.create_view(view);
    let invalid = pollster::block_on(invalid.pop());
    let oom = pollster::block_on(oom.pop());
    refused(oom, invalid).map(|()| (texture, view, bytes))
}

/// A bottom-level acceleration structure of the ray tracer, or why it could
/// not be made. A refused one comes back from wgpu as an invalid level with
/// no handle: placed in a top level or built with others, it voided every
/// frame after it (#4845, and a grid session of 2026-11-28: "Blas … is
/// used before it is built" on every submit, the window stuck on its last
/// image). The caller leaves the faces it was for untraced and tries again
/// later (rt_levels.rs).
pub fn try_blas(
    device: &wgpu::Device,
    desc: &wgpu::CreateBlasDescriptor,
    sizes: wgpu::BlasGeometrySizeDescriptors,
) -> Result<wgpu::Blas, String> {
    let injected = blas_refused();
    let sizes = if injected { refused_sizes(sizes) } else { sizes };
    let oom = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let invalid = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let blas = device.create_blas(desc, sizes);
    let invalid = pollster::block_on(invalid.pop());
    let oom = pollster::block_on(oom.pop());
    // (made for sizes it does not hold: refused whatever wgpu said)
    if injected {
        note_full();
        return Err("out of video memory (AURORA_GPU_OOM_BLAS)".to_owned());
    }
    for e in oom.iter().chain(&invalid) {
        say(e);
    }
    note_if_memory(oom.as_ref(), invalid.as_ref());
    // (wgpu gives a handle to every level it made, none to one it refused)
    match (oom.or(invalid), blas.handle()) {
        (None, Some(_)) => Ok(blas),
        (Some(e), _) => Err(reason(&e.to_string())),
        (None, None) => Err("the level came back invalid".to_owned()),
    }
}

/// A top-level acceleration structure, or why it could not be made.
pub fn try_tlas(device: &wgpu::Device, desc: &wgpu::CreateTlasDescriptor) -> Result<wgpu::Tlas, String> {
    if blas_refused() {
        note_full();
        return Err("out of video memory (AURORA_GPU_OOM_BLAS)".to_owned());
    }
    let oom = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let invalid = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let tlas = device.create_tlas(desc);
    let invalid = pollster::block_on(invalid.pop());
    let oom = pollster::block_on(oom.pop());
    for e in oom.iter().chain(&invalid) {
        say(e);
    }
    note_if_memory(oom.as_ref(), invalid.as_ref());
    match oom.or(invalid) {
        None => Ok(tlas),
        Some(e) => Err(reason(&e.to_string())),
    }
}

/// `AURORA_GPU_OOM_BLAS=<seconds>[,<after seconds>]`: for that long after
/// the first acceleration structure made (or after that delay), every new
/// one counts as refused by a full video memory (testing). A bottom level
/// is then really made invalid ([`refused_sizes`]), the object wgpu leaves
/// when the card is full, without filling the card; a top level is refused
/// before it is made.
fn blas_refused() -> bool {
    static WINDOW: OnceLock<Option<InjectedOom>> = OnceLock::new();
    let window = *WINDOW.get_or_init(|| {
        std::env::var("AURORA_GPU_OOM_BLAS")
            .ok()
            .and_then(|v| parse_blas_oom(&v, Instant::now()))
    });
    window.is_some_and(|w| w.active(Instant::now()))
}

/// `AURORA_GPU_OOM_RT=<seconds>[,<after seconds>]`: for that long after
/// ray tracing's render targets are first asked for (or after that delay),
/// they come back invalid as if video memory were full (testing): made with
/// no usage, as for `AURORA_GPU_OOM_TARGETS`, so whatever set they are part
/// of is refused, and one without them is not. The [`scoped`] they are made
/// in is told it was the memory: wgpu's own words for them are those of a bug
/// ([`memory_refused`]).
pub fn rt_targets_refused() -> bool {
    static WINDOW: OnceLock<Option<InjectedOom>> = OnceLock::new();
    let window = *WINDOW.get_or_init(|| {
        std::env::var("AURORA_GPU_OOM_RT")
            .ok()
            .and_then(|v| parse_blas_oom(&v, Instant::now()))
    });
    let refused = window.is_some_and(|w| w.active(Instant::now()));
    if refused && let Some(scope) = enclosing() {
        scope.oom.store(true, Ordering::Relaxed);
    }
    refused
}

/// `<seconds>[,<after seconds>]` of `AURORA_GPU_OOM_BLAS`, from `now`: the
/// window of [`parse_oom`], for every size.
fn parse_blas_oom(value: &str, now: Instant) -> Option<InjectedOom> {
    parse_oom(&format!("0,{}", value.trim()), now).filter(|w| w.until.is_some())
}

/// Sizes wgpu refuses (an index count without its format, or a format
/// without its count), for [`blas_refused`].
fn refused_sizes(sizes: wgpu::BlasGeometrySizeDescriptors) -> wgpu::BlasGeometrySizeDescriptors {
    match sizes {
        wgpu::BlasGeometrySizeDescriptors::Triangles { mut descriptors } => {
            for d in &mut descriptors {
                (d.index_format, d.index_count) = match d.index_count {
                    Some(_) => (None, Some(3)),
                    None => (Some(wgpu::IndexFormat::Uint16), None),
                };
            }
            wgpu::BlasGeometrySizeDescriptors::Triangles { descriptors }
        }
        other => other,
    }
}

/// `DeviceExt::create_buffer_init` without its panic: wgpu's helper maps the
/// new buffer and `expect`s the mapping, so a buffer the full card refused
/// ended the viewer ("night sky stars" at start with the card full, "water
/// effects" on a lost device, #1892). Here a refused buffer comes back
/// invalid and unfilled, like any other object the memory refused, and the
/// error scopes around it see the failure.
pub fn buffer_init(device: &wgpu::Device, label: &str, contents: &[u8], usage: wgpu::BufferUsages) -> wgpu::Buffer {
    let (buffer, refused) = filled(device, label, contents, usage);
    if let Some(why) = refused {
        log::warn!("{label}: buffer refused ({why})");
    }
    buffer
}

/// [`buffer_init`] for a buffer the caller can do without: the reason when
/// the memory or a lost device refused it, so that nothing copies from an
/// unfilled buffer (an invalid source voids the encoder's whole command
/// buffer). The caller says so in the log.
pub fn try_buffer_init(device: &wgpu::Device, label: &str, contents: &[u8], usage: wgpu::BufferUsages) -> Result<wgpu::Buffer, String> {
    match filled(device, label, contents, usage) {
        (buffer, None) => Ok(buffer),
        (_, Some(why)) => Err(why),
    }
}

/// The buffer made and filled, and why it could not be filled: mapped at
/// its creation, whose mapping a refused buffer does not give.
fn filled(device: &wgpu::Device, label: &str, contents: &[u8], usage: wgpu::BufferUsages) -> (wgpu::Buffer, Option<String>) {
    let align = wgpu::COPY_BUFFER_ALIGNMENT;
    let size = (contents.len() as u64).div_ceil(align).max(1) * align;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: if contents.is_empty() { 0 } else { size },
        usage,
        mapped_at_creation: !contents.is_empty(),
    });
    if contents.is_empty() {
        return (buffer, None);
    }
    let refused = match buffer.get_mapped_range_mut(..) {
        Ok(mut view) => {
            view.slice(..contents.len()).copy_from_slice(contents);
            drop(view);
            buffer.unmap();
            None
        }
        Err(e) => Some(reason(&e.to_string())),
    };
    (buffer, refused)
}

/// Runs `make`, which makes GPU objects with no check of their own (a set
/// of render targets and what binds them), and says whether the memory
/// refused them. Whatever came back invalid is `make`'s to drop: unlike
/// [`try_texture`] there is nothing to fall back on but trying again.
pub fn scoped<T>(device: &wgpu::Device, make: impl FnOnce() -> T) -> (T, bool) {
    let (made, oom, invalid) = scoped_apart(device, make);
    (made, oom || invalid)
}

/// [`scoped`], with the two signs of a refusal apart: (made, the memory
/// said so, an object came back invalid). What worker threads `make`
/// starts catch in their own scopes counts too ([`on_worker`]).
pub fn scoped_apart<T>(device: &wgpu::Device, make: impl FnOnce() -> T) -> (T, bool, bool) {
    let (made, oom, invalid, _) = scoped_full(device, make);
    (made, oom, invalid)
}

/// [`scoped_apart`] for a caller that must refuse anything the device
/// refused (shader_reload.rs, pipeline_fold.rs): the first validation,
/// internal or memory error of this thread or of the workers it started,
/// as text.
pub fn scoped_error<T>(device: &wgpu::Device, make: impl FnOnce() -> T) -> (T, Option<String>) {
    let (made, _, _, error) = scoped_full(device, make);
    (made, error)
}

/// `internal`: wgpu's internal errors, what a driver's compiler failing
/// is to wgpu (wgpu-core 30: `hal::PipelineError::Linkage` becomes
/// `CreateRenderPipelineError::Internal`, Apple's compiler crashing in
/// `MTLCompilerService` among them). Without that scope a pipeline Metal
/// could not compile came back invalid with no error in the scope, and a
/// folded set that held one was drawn: every frame rejected, a black
/// screen (an M3, 2026-12-09). They count in the error's text only: a
/// pipeline the driver cannot compile is not a sign of a full memory
/// ([`memory_refused`]), so a renderer's start is not made again for it.
fn scoped_full<T>(device: &wgpu::Device, make: impl FnOnce() -> T) -> (T, bool, bool, Option<String>) {
    let oom = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let invalid = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
    let workers = Arc::new(WorkerRefusals::default());
    // the outer scope's back after `make`, a panic in it included (a
    // renderer start caught by `start_guarded`)
    struct Restore(Option<Arc<WorkerRefusals>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let outer = self.0.take();
            ENCLOSING.with(|e| *e.borrow_mut() = outer);
        }
    }
    let restore = Restore(ENCLOSING.with(|e| e.replace(Some(workers.clone()))));
    let made = make();
    drop(restore);
    let internal = pollster::block_on(internal.pop());
    let invalid = pollster::block_on(invalid.pop());
    let oom = pollster::block_on(oom.pop());
    let is_invalid = memory_refused(None, invalid.as_ref().map(ToString::to_string).as_deref());
    // said as outside a scope, refused or not
    for e in oom.iter().chain(&invalid).chain(&internal) {
        say(e);
    }
    let error = oom
        .iter()
        .chain(&invalid)
        .chain(&internal)
        .map(crate::main_thread::error_text)
        .next()
        .or_else(|| workers.error.lock().ok().and_then(|e| e.clone()));
    let (oom, is_invalid) = (
        oom.is_some() || workers.oom.load(Ordering::Relaxed),
        is_invalid || workers.invalid.load(Ordering::Relaxed),
    );
    if oom || is_invalid {
        note_full();
    }
    (made, oom, is_invalid, error)
}

/// What the scopes of worker threads caught for the [`scoped_apart`] whose
/// work started them: wgpu's error scopes belong to one thread, and what a
/// worker makes would otherwise reach only the device's handler.
#[derive(Default)]
pub struct WorkerRefusals {
    oom: AtomicBool,
    invalid: AtomicBool,
    /// The first error a worker's scopes caught, whatever it was.
    error: Mutex<Option<String>>,
}

thread_local! {
    static ENCLOSING: RefCell<Option<Arc<WorkerRefusals>>> = const { RefCell::new(None) };
}

/// The [`scoped_apart`] this thread is inside, for the workers it starts.
pub fn enclosing() -> Option<Arc<WorkerRefusals>> {
    ENCLOSING.with(|e| e.borrow().clone())
}

/// Whether this thread is inside a [`scoped`], [`scoped_apart`] or
/// [`scoped_error`] (or a worker's [`on_worker`]): what the device refuses
/// there goes to its scopes, not to the device's handler (device_lost.rs
/// `submit_tracked`).
pub fn in_scope() -> bool {
    ENCLOSING.with(|e| e.borrow().is_some())
}

/// On a worker thread: `work` in scopes of its own when `parent` is a
/// making thread's [`scoped_apart`], what they catch reported to it.
pub fn on_worker<T>(device: &wgpu::Device, parent: Option<&WorkerRefusals>, work: impl FnOnce() -> T) -> T {
    let Some(parent) = parent else { return work() };
    let (made, oom, invalid, error) = scoped_full(device, work);
    parent.oom.fetch_or(oom, Ordering::Relaxed);
    parent.invalid.fetch_or(invalid, Ordering::Relaxed);
    if let (Some(error), Ok(mut first)) = (error, parent.error.lock()) {
        first.get_or_insert(error);
    }
    made
}

/// An error a scope nested in this thread's [`scoped_error`] caught and kept
/// for itself (renderer.rs `make_pipeline_folded`, which counts and logs a
/// pipeline the driver could not compile): told to the enclosing scope, in
/// its error's text only, as a worker's error is ([`on_worker`]). Without it
/// a folded set whose pipelines failed was taken for made (pipeline_fold.rs
/// `compile`), and a shader reload too.
pub fn note_caught_error(error: String) {
    if let Some(enclosing) = enclosing()
        && let Ok(mut first) = enclosing.error.lock()
    {
        first.get_or_insert(error);
    }
}

/// An error a scope caught, written as the device's handler writes the
/// others (main_thread.rs): the crash report's `GPU errors` row reads these
/// lines, and an out-of-memory names its call there with its sources
/// (#2482). Throttled the same way: a window dragged while the targets are
/// refused tries at every step.
fn say(error: &wgpu::Error) {
    static THROTTLE: OnceLock<Mutex<LogThrottle>> = OnceLock::new();
    let message = format!("wgpu error: {}", crate::main_thread::error_text(error));
    let line = THROTTLE
        .get_or_init(|| Mutex::new(LogThrottle::new(Duration::from_secs(10))))
        .lock()
        .ok()
        .and_then(|mut t| t.note(&message, Instant::now()));
    if let Some(line) = line {
        log::error!("{line}");
    }
}

/// Whether a scope's errors mean the memory ran out: wgpu said so, or an
/// object came back invalid, which is all that shows of a failed allocation
/// the driver reports as unexpected (see the module). Any other validation
/// error is a bug of ours and retrying would not cure it: a shader the
/// device refuses ("Entry point fs_blend_once at Fragment is invalid") had
/// the renderer wait for free memory forever on every Mac (#3751).
fn memory_refused(oom: Option<&str>, invalid: Option<&str>) -> bool {
    oom.is_some() || invalid.is_some_and(|e| e.lines().any(invalid_for_memory))
}

/// wgpu's words for an object it could not make ("Buffer with 'vertex
/// arena' label is invalid"), for one memory may have refused: a shader
/// module, and a pipeline made from it, are invalid only when the device
/// does not take the shader (a pipeline the memory refuses says
/// out-of-memory).
fn invalid_for_memory(line: &str) -> bool {
    let line = line.trim();
    line.ends_with(" label is invalid")
        && !["ShaderModule ", "RenderPipeline ", "ComputePipeline "]
            .iter()
            .any(|kind| line.starts_with(kind))
}

/// What the error scopes around one object caught: its refusal, noted as
/// the memory's ([`note_full`]) only when it is (an object come back
/// invalid for another reason turns nothing off).
fn refused(oom: Option<wgpu::Error>, invalid: Option<wgpu::Error>) -> Result<(), String> {
    note_if_memory(oom.as_ref(), invalid.as_ref());
    match invalid.or(oom) {
        None => Ok(()),
        Some(e) => Err(reason(&e.to_string())),
    }
}

/// [`note_full`] when what the scopes caught is the memory's refusal.
fn note_if_memory(oom: Option<&wgpu::Error>, invalid: Option<&wgpu::Error>) {
    let invalid_text = invalid.map(ToString::to_string);
    if memory_refused(oom.map(|_| ""), invalid_text.as_deref()) {
        note_full();
    }
}

/// The error's reason (wgpu's text spreads over several lines, the last
/// one says most).
fn reason(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    lines.last().map_or_else(|| text.trim().to_owned(), |l| (*l).to_owned())
}

/// `AURORA_GPU_OOM=<MB>[,<seconds>]`: every allocation of at least that
/// size fails as if video memory were full (testing; 0 fails them all),
/// for the whole run or, with a duration, that long after the first
/// allocation checked: the memory then comes back, as when another program
/// that held it closes.
pub(crate) fn injected_failure(bytes: u64) -> Option<String> {
    static LIMIT: OnceLock<Option<InjectedOom>> = OnceLock::new();
    let limit = *LIMIT.get_or_init(|| std::env::var("AURORA_GPU_OOM").ok().and_then(|v| parse_oom(&v, Instant::now())));
    let refused = limit
        .filter(|oom| bytes >= oom.bytes && oom.active(Instant::now()))
        .map(|_| "out of video memory (AURORA_GPU_OOM)".to_owned());
    if refused.is_some() {
        note_full();
    }
    refused
}

/// When video memory last refused something, anywhere: a growth, a set of
/// targets, or an object wgpu reported out of memory outside any scope
/// (the device's error handler, main_thread.rs). What can do without its
/// memory gives it back while this is recent (frame generation,
/// `frame_gen::memory_settled`).
static LAST_FULL: Mutex<Option<Instant>> = Mutex::new(None);

/// Video memory refused something now ([`full_since`]).
pub fn note_full() {
    if let Ok(mut last) = LAST_FULL.lock() {
        *last = Some(Instant::now());
    }
}

/// When video memory last refused something ([`note_full`]).
pub fn full_since() -> Option<Instant> {
    LAST_FULL.lock().ok().and_then(|last| *last)
}

/// `AURORA_GPU_OOM`, read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct InjectedOom {
    bytes: u64,
    /// From when (the viewer's start otherwise).
    from: Option<Instant>,
    /// Until when (the whole run otherwise).
    until: Option<Instant>,
}

impl InjectedOom {
    fn active(&self, now: Instant) -> bool {
        self.from.is_none_or(|t| now >= t) && self.until.is_none_or(|t| now < t)
    }
}

/// `<MB>[,<seconds>[,<after seconds>]]` of `AURORA_GPU_OOM`, from `now`
/// (the first allocation): the size, for how long, and after how long it
/// starts. A start after the first frames lets the reserved textures and
/// the first pages be made, as on a card another program fills later.
fn parse_oom(value: &str, now: Instant) -> Option<InjectedOom> {
    let mut parts = value.split(',').map(str::trim);
    let mb = parts.next()?.parse::<u64>().ok()?;
    let seconds = |p: Option<&str>| -> Option<Option<Duration>> {
        match p {
            Some(s) => s.parse().ok().map(|s| Some(Duration::from_secs(s))),
            None => Some(None),
        }
    };
    let length = seconds(parts.next())?;
    let after = seconds(parts.next())?;
    if parts.next().is_some() {
        return None;
    }
    let from = after.map(|d| now + d);
    let start = from.unwrap_or(now);
    Some(InjectedOom {
        bytes: mb << 20,
        from,
        until: length.map(|d| start + d),
    })
}

/// `AURORA_GPU_OOM_TARGETS=<seconds>`: for that long after the first frame
/// target made, the render targets come back invalid as if video memory
/// were full (testing). They are made with no usage, which wgpu refuses:
/// the same invalid texture a full card leaves, in a real device, without
/// filling the card.
pub fn targets_refused() -> bool {
    static UNTIL: OnceLock<Option<Instant>> = OnceLock::new();
    let until = *UNTIL.get_or_init(|| {
        std::env::var("AURORA_GPU_OOM_TARGETS")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map(|seconds| Instant::now() + Duration::from_secs(seconds))
    });
    until.is_some_and(|t| Instant::now() < t)
}

/// Set while a test remake is applied (`remake_test`).
static REMAKE_REFUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The usage an atlas or probe texture is made with: none while a test
/// remake refuses it, which leaves the invalid texture a full card leaves.
pub fn remake_usage(usage: wgpu::TextureUsages) -> wgpu::TextureUsages {
    start_usage(usage, REMAKE_REFUSED.load(std::sync::atomic::Ordering::Relaxed))
}

static REMAKE_DONE: [std::sync::atomic::AtomicBool; 2] =
    [std::sync::atomic::AtomicBool::new(false), std::sync::atomic::AtomicBool::new(false)];
const REMAKE_SWITCHES: [&str; 2] = ["AURORA_GPU_OOM_REMAKE_ATLAS", "AURORA_GPU_OOM_REMAKE_PROBES"];

/// Seconds since the first frame asked, and whether switch `i`'s time has come.
fn remake_time(i: usize) -> bool {
    static START: OnceLock<Instant> = OnceLock::new();
    let age = START.get_or_init(Instant::now).elapsed();
    std::env::var(REMAKE_SWITCHES[i])
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .is_some_and(|s| age >= Duration::from_secs(s))
}

/// A test remake waits to be applied: the frame applies its settings though none changed.
pub fn remake_due() -> bool {
    (0..2).any(|i| remake_time(i) && !REMAKE_DONE[i].load(std::sync::atomic::Ordering::Relaxed))
}

/// Ends the refusal `remake_test` began.
pub fn remake_test_done() {
    REMAKE_REFUSED.store(false, std::sync::atomic::Ordering::Relaxed);
}

/// `AURORA_GPU_OOM_REMAKE_ATLAS=<seconds>` and
/// `AURORA_GPU_OOM_REMAKE_PROBES=<seconds>` (testing only): that long after
/// the first frame, the shadow atlas's size or the probe count is changed
/// once, as by the settings, and the textures made for it are refused.
/// Returns whether the refusal is on for the apply that follows.
pub fn remake_test(shadow_resolution: &mut u32, probe_slots: &mut u32) -> bool {
    let mut refuse = false;
    for i in 0..2 {
        // (once only: the settings the refused apply stored differ from the
        // frame's, so the next apply comes at once, and a change made again
        // there flipped the atlas at every frame for the rest of the run)
        if !remake_time(i) || REMAKE_DONE[i].swap(true, std::sync::atomic::Ordering::Relaxed) {
            continue;
        }
        if i == 0 {
            *shadow_resolution = remake_resolution(*shadow_resolution);
        } else {
            *probe_slots = if *probe_slots == 16 { 32 } else { 16 };
        }
        log::warn!("{}: the remake is refused", REMAKE_SWITCHES[i]);
        refuse = true;
    }
    REMAKE_REFUSED.store(refuse, std::sync::atomic::Ordering::Relaxed);
    refuse
}

/// The other atlas size a test remake asks for.
fn remake_resolution(current: u32) -> u32 {
    if current == 1024 { 2048 } else { 1024 }
}

#[cfg(test)]
mod remake_tests {
    use super::remake_resolution;

    #[test]
    fn remake_asks_another_size() {
        assert_eq!(remake_resolution(1024), 2048);
        assert_eq!(remake_resolution(2048), 1024);
        assert_ne!(remake_resolution(4096), 4096);
    }
}

/// `AURORA_GPU_OOM_FIRST_USE=<seconds>`: for that long after the first
/// target made on first use (the selection outline, the depth of field, a
/// photo look, RLVa's spheres, the rigged blend depth…), every such target
/// counts as refused by a full video memory (testing): the target is made,
/// then let go as a refused one would be, which tests what follows without
/// filling the card.
pub fn first_use_refused() -> bool {
    static UNTIL: OnceLock<Option<Instant>> = OnceLock::new();
    let until = *UNTIL.get_or_init(|| {
        std::env::var("AURORA_GPU_OOM_FIRST_USE")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map(|seconds| Instant::now() + Duration::from_secs(seconds))
    });
    until.is_some_and(|t| Instant::now() < t)
}

/// `AURORA_GPU_OOM_NEEDED=<times>[,<after seconds>]`: that many targets a
/// frame cannot go without (`Refusals::first_use`) count as refused by a full
/// video memory, one after the other, from the first one asked for or that
/// long after it (testing): once, as beside targets that are about to give
/// their room back; twice, as on a card without room for both. The target is
/// made all the same, so the frame that finds it is drawn, not lost as on a
/// full card. A remade TAA history counts too.
pub fn needed_refused() -> bool {
    static LEFT: OnceLock<Option<(std::sync::atomic::AtomicU32, Instant)>> = OnceLock::new();
    let left = LEFT.get_or_init(|| {
        let (times, after) = std::env::var("AURORA_GPU_OOM_NEEDED").ok().and_then(|v| parse_needed(&v))?;
        Some((times.into(), Instant::now() + after))
    });
    left.as_ref().is_some_and(|(left, from)| {
        Instant::now() >= *from
            && left
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |left| left.checked_sub(1))
                .is_ok()
    })
}

/// `<times>[,<after seconds>]` of `AURORA_GPU_OOM_NEEDED`.
fn parse_needed(value: &str) -> Option<(u32, Duration)> {
    let (times, after) = value.split_once(',').unwrap_or((value, "0"));
    Some((times.trim().parse().ok()?, Duration::from_secs(after.trim().parse().ok()?)))
}

/// Whether the device refuses even a small buffer mapped at its creation,
/// as egui-wgpu's `Renderer::new` makes its own through wgpu's
/// `create_buffer_init`, which panics on one refused (#3867). Asked in
/// scopes of its own, before the renderer's first allocation. `None`: it
/// came through. Refused by the video memory: `VideoMemoryFull`; refused for
/// another reason: `Device`, so that the box gives the driver advice and
/// not the programs to close. `AURORA_GPU_OOM_UI=1` refuses it as a full
/// memory (testing).
pub fn mapped_buffer_refused(device: &wgpu::Device) -> Option<crate::RenderError> {
    if std::env::var_os("AURORA_GPU_OOM_UI").is_some_and(|v| v == "1") {
        log::warn!("egui buffers: refused by AURORA_GPU_OOM_UI");
        return Some(crate::RenderError::VideoMemoryFull);
    }
    let oom = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let invalid = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let probe = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("egui buffer probe"),
        size: 256,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: true,
    });
    let invalid = pollster::block_on(invalid.pop());
    let oom = pollster::block_on(oom.pop());
    for e in oom.iter().chain(&invalid) {
        say(e);
    }
    if oom.is_some() {
        log::warn!("egui buffers: the video memory refused a small mapped buffer");
        return Some(crate::RenderError::VideoMemoryFull);
    }
    if let Some(e) = invalid {
        log::warn!("egui buffers: a small mapped buffer was refused, not for memory");
        return Some(crate::RenderError::Device(e.to_string()));
    }
    probe.unmap();
    None
}

/// `AURORA_GPU_OOM_START=<seconds>`: for that long after the renderer is
/// first made, its placeholder textures come back invalid as if video
/// memory were full, at start and at each remake of the renderer
/// (testing). Made with no usage, as for `AURORA_GPU_OOM_TARGETS`.
pub fn start_refused() -> bool {
    static UNTIL: OnceLock<Option<Instant>> = OnceLock::new();
    let until = *UNTIL.get_or_init(|| {
        std::env::var("AURORA_GPU_OOM_START")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map(|seconds| Instant::now() + Duration::from_secs(seconds))
    });
    until.is_some_and(|t| Instant::now() < t)
}

/// The usage a placeholder texture is made with: none while
/// `AURORA_GPU_OOM_START` refuses it, which wgpu answers with an invalid
/// texture.
pub fn start_usage(usage: wgpu::TextureUsages, refuse: bool) -> wgpu::TextureUsages {
    if refuse { wgpu::TextureUsages::empty() } else { usage }
}

/// Whether a renderer whose start scope saw these errors is made again
/// later. Refused render targets leave invalid views in what binds them,
/// made outside their own scope: with them refused, only the memory's own
/// word counts (any resource it refuses says so when it is made), and the
/// targets' retry is left to bring the world back. A refusal on a device
/// lost meanwhile is the loss, which ends the viewer (or recovers it), not
/// a full video memory.
pub fn start_remade(oom: bool, invalid: bool, targets_refused: bool, lost: bool) -> bool {
    (oom || (invalid && !targets_refused)) && !lost
}

/// The interface's blur and glass of a window this size fall under
/// `AURORA_GPU_OOM`, as a texture of the window's size.
pub fn ui_targets_refused(size: [u32; 2]) -> bool {
    injected_failure(u64::from(size[0]) * u64::from(size[1]) * 4).is_some()
}

/// When to try an allocation again after it failed: 2 s, then twice as
/// long each time up to 30 s, back to nothing after a success. Memory frees
/// up when another program closes; trying every frame meanwhile would cost
/// a failed allocation per frame.
#[derive(Debug, Default, Clone)]
pub struct Backoff {
    next: Option<Instant>,
    wait: Duration,
}

impl Backoff {
    pub(crate) const FIRST: Duration = Duration::from_secs(2);
    const LONGEST: Duration = Duration::from_secs(30);

    pub fn ready(&self, now: Instant) -> bool {
        self.next.is_none_or(|t| now >= t)
    }

    /// Only advance the first mesh retry. Stay in the waiting state so
    /// prefetch does not see a success. If there is still no room, start
    /// the first delay over instead of doubling it for the early try.
    pub(crate) fn advance_first(&mut self, now: Instant) -> bool {
        if self.wait != Self::FIRST || self.ready(now) {
            return false;
        }
        self.next = Some(now);
        self.wait = Duration::ZERO;
        true
    }

    pub fn failed(&mut self, now: Instant) {
        self.wait = if self.wait.is_zero() {
            Self::FIRST
        } else {
            (self.wait * 2).min(Self::LONGEST)
        };
        self.next = Some(now + self.wait);
    }

    /// A try that failed, which lengthens the wait only when it was due:
    /// the first failure, or a try at or after the scheduled time. A try
    /// made early (the window resized while waiting) keeps the schedule;
    /// dragging the window's edge would otherwise put the next try 30 s
    /// away.
    pub fn failed_try(&mut self, now: Instant) {
        if self.ready(now) {
            self.failed(now);
        }
    }

    pub fn succeeded(&mut self) {
        *self = Self::default();
    }

    /// A try that worked, when what follows it in the same frame can still
    /// be refused (a photo's blend order fronts after the render targets, the
    /// labels' glass after the glass): the wait is kept, so a refusal right
    /// after lengthens it instead of starting again at 2 s, which would
    /// rebuild the whole set every 2 s for good. [`Self::settle`] ends it
    /// once a frame went through.
    pub fn made(&mut self) {
        self.next = None;
    }

    /// The end of a frame: with no failure waited out, the wait goes back to
    /// nothing, as after [`Self::succeeded`].
    pub fn settle(&mut self) {
        if self.next.is_none() {
            self.wait = Duration::ZERO;
        }
    }

    /// A failure is being waited out.
    pub fn waiting(&self) -> bool {
        self.next.is_some()
    }

    /// When the next try is due, while a failure is being waited out.
    pub fn next_try(&self) -> Option<Instant> {
        self.next
    }
}

/// What a full video memory refused of the targets a frame draws into,
/// and when to try again. The render targets (`targets`) are made as a set
/// at a resize or a setting; others are made on first use, mid-frame:
///
/// - **required** ones the frame cannot go without (RLVa's spheres and
///   reduced scene, the TAA history of a setting change): refused, the
///   frame shows the interface alone, as for the render targets. Drawn
///   without RLVa's targets, a frame would show what RLVa hides. They wait
///   on the render targets' wait, which a remade set keeps until the frame
///   goes through (`Backoff::made`): otherwise every remade set would start
///   it again at 2 s, and the world come and go every 2 s;
/// - **extras** the frame can go without (the selection outline, the depth
///   of field, a photo look): refused, the frame is drawn without them
///   until their wait (`extras`) is over.
#[derive(Debug, Default)]
pub struct Refusals {
    /// The render targets came back invalid (video memory full): frames
    /// show the interface alone until they can be made
    /// (`RenderStats::video_memory_full`). Without this, every frame after
    /// them failed and the window stayed black for the rest of the session.
    pub targets: bool,
    /// When to try the render targets again.
    pub targets_backoff: Backoff,
    /// A stop of the world was said and its end not yet: the end is said
    /// once a frame goes through ([`Self::settle`]), not when the render
    /// targets are remade, since a required target can refuse right after.
    said: bool,
    /// What stopped the world last is a required target made on first use, in
    /// a frame whose render targets were there: what they hold may be what
    /// left it no room (`Backend::rebuild_targets`).
    pub first_use_refused: bool,
    /// A photo or a 360° picture was drawn since the window's last own frame
    /// ([`Self::picture_over`]).
    picture: bool,
    /// The render targets before these were let go first and the frames sent
    /// waited for (`Backend::let_targets_go`), and no frame went through
    /// since: a required target refused now has no room ([`Self::remake`]).
    pub alone: bool,
    extras: Backoff,
    /// The water's scene copy (`Targets::water_copy`), an extra with a wait
    /// of its own: a full-size texture, tried before the others in a
    /// frame, it would keep them waiting on its refusals while they fit.
    water_copy: Backoff,
    /// Optional fine waves must not delay the film shutter or the scene copy.
    fine_ocean: Backoff,
    /// The shadow atlas and the reflection probes asked again after a
    /// refusal, each with a wait of its own: they are tried first in a
    /// frame, and one that stays refused would keep the other and the
    /// extras waiting while they fit.
    shadow_atlas: Backoff,
    probes: Backoff,
    /// What the order of the blended faces draws into (`Targets::blend_layers`
    /// and `blend_exact`), extras with a wait each: the faces are drawn
    /// without them too ([`Self::blend`]).
    blend_layers: Backoff,
    blend_exact: Backoff,
    /// The exact order is refused: said to the viewer, which gives the faces
    /// sorted meanwhile (`RenderStats::blend_exact_refused`).
    pub exact_refused: bool,
    /// When a render target or a required target was last refused
    /// ([`Self::required_quiet`]).
    required_refused: Option<Instant>,
    /// The same without what a photo was refused ([`Self::blend_ready`]).
    window_refused: Option<Instant>,
    /// A photo is being drawn, at its own size: what it has no room for, the
    /// window's targets, made again after it, may have.
    pub photo: bool,
}

impl Refusals {
    /// The render targets are refused and due another try.
    pub fn targets_due(&self, now: Instant) -> bool {
        self.targets && self.targets_backoff.ready(now)
    }

    fn required_failed(&mut self, now: Instant) {
        self.required_refused = Some(now);
        if !self.photo {
            self.window_refused = Some(now);
        }
    }

    /// The render targets were refused; true the first time (to say so).
    pub fn targets_failed(&mut self, now: Instant) -> bool {
        self.required_failed(now);
        let first = !self.said;
        self.said = true;
        self.targets = true;
        // a resize, a setting or a photo while refused is a try too, but
        // only a due one lengthens the wait
        self.targets_backoff.failed_try(now);
        first
    }

    /// The render targets were made. The wait is kept until the frame ends
    /// ([`Self::settle`]): a required target refused right after lengthens
    /// it (`Backoff::made`).
    pub fn targets_made(&mut self) {
        self.targets = false;
        self.targets_backoff.made();
    }

    /// The outcome of a required target made on first use; true the first
    /// time it stops the world (to say so). Refused, it waits on the render
    /// targets' wait: the next due try makes every target again.
    pub fn first_use(&mut self, refused: bool, now: Instant) -> bool {
        if !refused {
            return false;
        }
        self.required_failed(now);
        let first = !self.said;
        self.said = true;
        self.targets = true;
        self.first_use_refused = true;
        self.targets_backoff.failed_try(now);
        first
    }

    /// A picture of its own size is drawn, `id` its `SnapshotSpec::id`: 0 for
    /// a preview.
    pub fn picture_drawn(&mut self, id: u32) {
        self.picture |= id != 0;
    }

    /// The window's first own frame after pictures: its render targets,
    /// refused as a photo or a 360° picture ended, are tried at once, not
    /// after the wait of a refused set: they were asked for while the
    /// picture's still held their room. Returns whether they are. Not after
    /// previews alone, drawn again every second or sooner: each would cost a
    /// refused set. (The Photo window draws one right after its photo.) Nor
    /// while the renderer waits for its `remake`, which makes them all.
    pub fn picture_over(&mut self, remake: bool) -> bool {
        let retry = std::mem::take(&mut self.picture) && self.targets && !remake;
        self.first_use_refused |= retry;
        retry
    }

    /// The render targets are about to be made again. `beside`: a required
    /// target was refused beside a set with ray tracing's targets. Returns
    /// whether ray tracing gives way to it. Not the first time: a set is made
    /// while the frames sent still hold the one before it, whose room comes
    /// back a moment later, so what fits may be refused. The same set is made
    /// once more with that one gone (`Backend::let_targets_go`), and only what
    /// is refused then has no room. Both are tried at once and leave no wait
    /// behind: refused without ray tracing too, the next try is due as after a
    /// first refusal.
    pub fn remake(&mut self, beside: bool) -> bool {
        if beside {
            self.targets_backoff.succeeded();
        }
        // (beside one, the targets before are let go: never a second time)
        std::mem::replace(&mut self.alone, beside) && beside
    }

    /// The end of a frame that went through (`Backoff::settle`); true the
    /// first time after a stop of the world (to say it is back).
    pub fn settle(&mut self) -> bool {
        self.targets_backoff.settle();
        // (a frame that found one refused comes here too, and is lost)
        self.alone &= self.targets;
        let back = self.said && !self.targets;
        if back {
            self.said = false;
        }
        back
    }

    /// No render target or required target refused for `quiet`: a large
    /// extra that may be what left them no room waits that long after
    /// (`Targets::water_copy`, [`Self::late_sets_ready`]), so they are made
    /// first.
    pub fn required_quiet(&self, now: Instant, quiet: std::time::Duration) -> bool {
        self.required_refused.is_none_or(|at| now.duration_since(at) >= quiet)
    }

    /// A shadow atlas or a set of reflection probes refused earlier may be
    /// asked for again, once its own wait is over too: not while the render
    /// targets are refused, nor for `quiet` after, since it would take the
    /// room they need and nothing gives it back. One smaller than the set
    /// kept (`shrinks`) does not wait for them: made, it gives them room.
    /// None is asked for while a photo or a film is drawn (`capturing`),
    /// which would restart the probes in the middle of it. Nothing is
    /// forgotten meanwhile: it is asked for after.
    pub fn late_sets_ready(&self, now: Instant, quiet: std::time::Duration, capturing: bool, shrinks: bool) -> bool {
        !capturing && (shrinks || (!self.targets && self.required_quiet(now, quiet)))
    }

    /// The last refusal of a render target or required target `old` knew
    /// of, kept by these refusals of a renderer made in its place.
    pub fn keep_required(&mut self, old: &Refusals) {
        self.required_refused = self.required_refused.max(old.required_refused);
        self.window_refused = self.window_refused.max(old.window_refused);
    }

    /// An extra may be made now.
    pub fn extras_ready(&self, now: Instant) -> bool {
        self.extras.ready(now)
    }

    /// The outcome of an extra made on first use; true the first time it
    /// is refused (to say so).
    pub fn extra(&mut self, refused: bool, now: Instant) -> bool {
        extra_outcome(&mut self.extras, refused, now)
    }

    /// The fine waves can retry once their own wait and the required targets' quiet period have passed.
    pub fn fine_ocean_ready(&self, now: Instant, quiet: std::time::Duration) -> bool {
        self.fine_ocean.ready(now) && self.required_quiet(now, quiet)
    }

    /// Record a fine wave allocation and report the first refusal in a run.
    pub fn fine_ocean(&mut self, refused: bool, now: Instant) -> bool {
        extra_outcome(&mut self.fine_ocean, refused, now)
    }

    /// The water's scene copy may be made now (`Self::water_copy`).
    pub fn water_copy_ready(&self, now: Instant) -> bool {
        self.water_copy.ready(now)
    }

    /// The outcome of the water's scene copy, as [`Self::extra`]'s but on
    /// its own wait: the other extras are not kept waiting by it.
    pub fn water_copy(&mut self, refused: bool, now: Instant) -> bool {
        extra_outcome(&mut self.water_copy, refused, now)
    }

    /// The shadow atlas may be asked for again (`Self::shadow_atlas`).
    pub fn shadow_atlas_ready(&self, now: Instant) -> bool {
        self.shadow_atlas.ready(now)
    }

    /// The outcome of the shadow atlas, as [`Self::extra`]'s but on its
    /// own wait.
    pub fn shadow_atlas(&mut self, refused: bool, now: Instant) -> bool {
        extra_outcome(&mut self.shadow_atlas, refused, now)
    }

    /// The reflection probes may be asked for again (`Self::probes`).
    pub fn probes_ready(&self, now: Instant) -> bool {
        self.probes.ready(now)
    }

    /// The outcome of the reflection probes, as [`Self::extra`]'s but on
    /// their own wait.
    pub fn probes(&mut self, refused: bool, now: Instant) -> bool {
        extra_outcome(&mut self.probes, refused, now)
    }

    /// The outcome of a target of the blended faces' order (the exact one's,
    /// or the copy of the depth), as [`Self::water_copy`]'s: taken as
    /// required, a card with no room for one showed the interface alone,
    /// made every target again and asked for the same one once more, for as
    /// long as it stayed full (#7166).
    pub fn blend(&mut self, exact: bool, refused: bool, now: Instant) -> bool {
        let wait = if exact { &mut self.blend_exact } else { &mut self.blend_layers };
        extra_outcome(wait, refused, now)
    }

    /// That target may be made now: its wait is over, and no required target
    /// was refused for `quiet`, which it may be what left no room for. (A
    /// photo gives the window's back before it takes its own: refused, it
    /// says nothing of the window's room, and the exact order is back with
    /// the window's next frame.)
    pub fn blend_ready(&self, exact: bool, now: Instant, quiet: Duration) -> bool {
        let wait = if exact { &self.blend_exact } else { &self.blend_layers };
        wait.ready(now) && self.window_refused.is_none_or(|at| now.duration_since(at) >= quiet)
    }

    /// Whether the window has no room for the exact order (`refused`), every
    /// frame it is asked; true when it starts to wait for a required target
    /// instead of its own refusal (`ready`, [`Self::blend_ready`]), which
    /// nothing else says.
    pub fn exact_outcome(&mut self, refused: bool, ready: bool) -> bool {
        let waits = refused && !ready && !self.exact_refused;
        self.exact_refused = refused;
        waits
    }
}

/// The outcome of an extra on `wait`; true the first time it is refused.
fn extra_outcome(wait: &mut Backoff, refused: bool, now: Instant) -> bool {
    if !refused {
        wait.succeeded();
        return false;
    }
    // Nothing tried for a whole wait after it was due: no extra was
    // needed meanwhile, and the memory may have come back and gone
    // again. Without a success to clear it, a refusal then went
    // unsaid and waited twice as long as a first one.
    if wait.next.is_some_and(|due| now >= due + wait.wait) {
        wait.succeeded();
    }
    let first = !wait.waiting();
    wait.failed_try(now);
    first
}

fn upload_capacity(needed: u64, limit: u64, ceiling: u64) -> u64 {
    let aligned = ceiling / wgpu::COPY_BUFFER_ALIGNMENT * wgpu::COPY_BUFFER_ALIGNMENT;
    needed
        .checked_next_power_of_two()
        .unwrap_or(limit)
        .min(aligned.max(needed))
        .min(limit)
}

/// Grow a buffer whose contents the caller uploads again in full. Retain
/// the valid allocation on failure; the caller must limit its upload and
/// draw count to the retained size. No old contents are copied.
pub fn grow_upload_buffer(device: &wgpu::Device, buffer: &mut wgpu::Buffer, backoff: &mut Backoff, label: &str, bytes: u64) -> bool {
    grow_upload_buffer_to(device, buffer, backoff, label, bytes, u64::MAX)
}

/// As for grow_upload_buffer, with a ceiling on speculative space, never
/// on the data. Keep the exact-size fallback after a failed allocation.
pub(crate) fn grow_upload_buffer_to(
    device: &wgpu::Device,
    buffer: &mut wgpu::Buffer,
    backoff: &mut Backoff,
    label: &str,
    bytes: u64,
    ceiling: u64,
) -> bool {
    if bytes <= buffer.size() {
        return true;
    }
    let now = Instant::now();
    if !backoff.ready(now) {
        return false;
    }
    let usage = buffer.usage();
    assert!(usage.contains(wgpu::BufferUsages::COPY_DST));
    let limits = device.limits();
    let limit = if usage.contains(wgpu::BufferUsages::STORAGE) {
        limits.max_buffer_size.min(limits.max_storage_buffer_binding_size)
    } else {
        limits.max_buffer_size
    } / wgpu::COPY_BUFFER_ALIGNMENT
        * wgpu::COPY_BUFFER_ALIGNMENT;
    let needed = bytes.checked_next_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT).unwrap_or(u64::MAX);
    let preferred = upload_capacity(needed, limit, ceiling);
    let mut failure = format!("{bytes} bytes exceed the buffer limit of {limit}");
    if needed <= limit {
        for size in [preferred, needed] {
            match try_buffer(
                device,
                &wgpu::BufferDescriptor {
                    label: Some(label),
                    size,
                    usage,
                    mapped_at_creation: false,
                },
            ) {
                Ok(replacement) => {
                    *buffer = replacement;
                    backoff.succeeded();
                    return true;
                }
                Err(e) => failure = e,
            }
            if preferred == needed {
                break;
            }
        }
    }
    if !backoff.waiting() {
        log::warn!(
            "{label} buffer not grown ({failure}): keeping {} bytes until memory is available",
            buffer.size()
        );
    }
    backoff.failed(now);
    false
}

/// Repeated log lines kept to one: the first time a message is seen it is
/// written, then at most once per period with how many times it came back.
#[derive(Debug)]
pub struct LogThrottle {
    period: Duration,
    seen: HashMap<String, (Instant, u64)>,
}

impl LogThrottle {
    pub fn new(period: Duration) -> Self {
        Self {
            period,
            seen: HashMap::new(),
        }
    }

    /// What to write for `message` now: the message itself the first time,
    /// a repeat line once the period is over, nothing in between.
    pub fn note(&mut self, message: &str, now: Instant) -> Option<String> {
        match self.seen.get_mut(message) {
            None => {
                // (a few kinds at most: forget the oldest beyond that)
                if self.seen.len() >= 64
                    && let Some(old) = self.seen.iter().min_by_key(|(_, (t, _))| *t).map(|(k, _)| k.clone())
                {
                    self.seen.remove(&old);
                }
                self.seen.insert(message.to_owned(), (now, 0));
                Some(message.to_owned())
            }
            Some((since, count)) => {
                *count += 1;
                if now.saturating_duration_since(*since) < self.period {
                    return None;
                }
                let line = format!(
                    "{message} (repeated {} times in the last {} s)",
                    count,
                    now.saturating_duration_since(*since).as_secs()
                );
                *since = now;
                *count = 0;
                Some(line)
            }
        }
    }
}

/// Capacities to try, largest first, for a growth from `old` elements that
/// wanted `cap` and needs at least `old + need`: `cap`, then halfway back
/// towards the minimum each time, then the minimum itself (rounded up to
/// `align` elements).
pub fn fallback_capacities(old: u32, need: u32, cap: u32, align: u32) -> Vec<u32> {
    let align = align.max(1);
    let min = old.saturating_add(need).div_ceil(align).saturating_mul(align);
    let mut out = Vec::new();
    if cap < min {
        return out;
    }
    let mut c = cap;
    while c > min {
        out.push(c);
        let next = (old + (c - old) / 2).div_ceil(align).saturating_mul(align);
        if next >= c {
            break;
        }
        c = next;
    }
    out.push(min);
    out
}

/// Bytes a growth ahead of need may take: what the video memory budget
/// leaves free, less a margin for everything else this frame and the next
/// ones need (a tenth of the budget, at least 512 MB).
pub fn ahead_allowance(budget: u64, usage: u64) -> u64 {
    let margin = (budget / 10).max(512 << 20);
    budget.saturating_sub(usage).saturating_sub(margin)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        static REFUSE_MADE: Cell<(usize, u64)> = const { Cell::new((0, 0)) };
    }

    #[test]
    fn smaller_upload_growth_never_truncates_an_entry_or_its_alignment() {
        let mib = 1_u64 << 20;
        for bytes in [4, 16 * mib, 16 * mib + 80, 20 * mib, 20 * mib + 16, 29 * mib, 34 * mib] {
            let full = bytes.next_power_of_two().min(36 * mib);
            assert_eq!(upload_capacity(bytes, 36 * mib, u64::MAX), full);
            for ceiling in [0, bytes - 1, bytes + 3, 20 * mib, 20 * mib + 3, 37 * mib] {
                let cap = upload_capacity(bytes, 36 * mib, ceiling);
                assert!((bytes..=full).contains(&cap));
                assert_eq!(cap % wgpu::COPY_BUFFER_ALIGNMENT, 0);
            }
        }
        assert_eq!(upload_capacity(17 * mib, 36 * mib, 20 * mib), 20 * mib);
        assert_eq!(upload_capacity(17 * mib, 19 * mib, 20 * mib), 19 * mib);
    }

    /// The next `n` [`try_made`] of this thread for at least `bytes` are
    /// refused as a full memory refuses them, with the two errors a refused
    /// texture leaves (its own, and its view's), and nothing is made: the
    /// memory's refusal without filling the card.
    pub(crate) fn refuse_made(n: usize, bytes: u64) {
        REFUSE_MADE.with(|c| c.set((n, bytes)));
    }

    /// How many of [`refuse_made`]'s refusals are left.
    pub(crate) fn refusals_left() -> usize {
        REFUSE_MADE.with(|c| c.get().0)
    }

    pub(super) fn made_refused(bytes: u64) -> Option<MadeRefused> {
        REFUSE_MADE.with(|c| {
            let (left, at_least) = c.get();
            (left > 0 && bytes >= at_least).then(|| {
                c.set((left - 1, at_least));
                MadeRefused {
                    reason: "Not enough memory left. (refuse_made)".to_owned(),
                    memory: true,
                    errors: vec!["wgpu error: out of memory".to_owned(), "wgpu error: invalid view".to_owned()],
                }
            })
        })
    }

    #[test]
    fn a_made_object_refused_says_why_and_hands_its_errors_back() {
        let oom = wgpu::Error::OutOfMemory {
            source: Box::new(std::io::Error::other("Not enough memory left.")),
        };
        let invalid = |what: &str| wgpu::Error::Validation {
            source: Box::new(std::io::Error::other("unused")),
            description: format!("Validation Error\n\nCaused by:\n  In Device::create_texture_view\n    {what}\n"),
        };
        let view = invalid("Texture with 'egui_texid_Managed(0)' label is invalid");
        assert!(made_refusal(None, None).is_none());
        // the memory's word first: the invalid view after it says less
        let both = made_refusal(Some(&oom), Some(&view)).expect("refused");
        assert_eq!((both.reason.as_str(), both.memory), ("Out of Memory", true));
        assert_eq!(both.errors.len(), 2);
        assert!(both.errors.iter().all(|e| e.starts_with("wgpu error: ")));
        assert!(both.errors[0].contains("Not enough memory left."), "{:?}", both.errors);
        assert!(both.errors[1].contains("label is invalid"));
        // only the invalid object: the memory's, as a failed allocation shows
        let alone = made_refusal(None, Some(&view)).expect("refused");
        assert_eq!(alone.reason, "Texture with 'egui_texid_Managed(0)' label is invalid");
        assert!(alone.memory);
        // any other validation error: the device will never take it
        let wide = made_refusal(None, Some(&invalid("Dimension X value 16385 exceeds the limit of 16384"))).expect("refused");
        assert!(!wide.memory);
        assert_eq!(wide.errors.len(), 1);
    }

    #[test]
    fn a_renderer_refused_at_start_is_made_again_unless_the_device_was_lost() {
        // (oom, invalid, targets refused, lost)
        assert!(start_remade(true, false, false, false));
        assert!(start_remade(false, true, false, false), "an invalid object with the targets made");
        assert!(start_remade(true, true, true, false), "the memory refused more than the targets");
        assert!(
            !start_remade(false, true, true, false),
            "what binds the refused targets: their own retry"
        );
        assert!(!start_remade(true, true, false, true), "a lost device is not a full video memory");
        assert!(!start_remade(false, false, false, false));
        assert!(!start_remade(false, false, true, false));
    }

    #[test]
    fn a_refused_start_texture_is_made_with_no_usage() {
        let u = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
        assert_eq!(start_usage(u, false), u);
        assert!(start_usage(u, true).is_empty());
    }

    #[test]
    #[ignore]
    fn upload_buffer_growth_respects_limits_and_keeps_the_previous_buffer() {
        let _gpu = crate::test_gpu::lock();
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::VULKAN;
        let instance = wgpu::Instance::new(desc);
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("Vulkan adapter");
        let mut limits = adapter.limits();
        limits.max_buffer_size = 1_500_000;
        limits.max_storage_buffer_binding_size = 1_500_000;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: limits,
            ..Default::default()
        }))
        .expect("GPU device");
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("upload growth"),
            size: 4096,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut backoff = Backoff::default();
        assert!(grow_upload_buffer(&device, &mut buffer, &mut backoff, "upload growth", 1_100_004));
        assert_eq!(buffer.size(), 1_500_000, "the power-of-two growth was capped to the device limit");
        let previous = buffer.clone();
        assert!(!grow_upload_buffer(&device, &mut buffer, &mut backoff, "upload growth", 1_500_004));
        assert_eq!(buffer, previous);
        assert!(!backoff.ready(Instant::now()));
        queue.write_buffer(&buffer, 0, &[1; 4096]);
        assert!(pollster::block_on(scope.pop()).is_none());
    }

    /// Run in a separate process with AURORA_GPU_OOM=0.
    #[test]
    #[ignore]
    fn refused_upload_buffer_growth_keeps_a_valid_buffer() {
        assert_eq!(std::env::var("AURORA_GPU_OOM").as_deref(), Ok("0"));
        let _gpu = crate::test_gpu::lock();
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::VULKAN;
        let instance = wgpu::Instance::new(desc);
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("Vulkan adapter");
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("GPU device");
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("upload growth"),
            size: 4096,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let previous = buffer.clone();
        let mut backoff = Backoff::default();
        assert!(!grow_upload_buffer(&device, &mut buffer, &mut backoff, "upload growth", 8192));
        assert_eq!(buffer, previous);
        assert_eq!(buffer.size(), 4096);
        assert!(!backoff.ready(Instant::now()));
        queue.write_buffer(&buffer, 0, &[1; 4096]);
        assert!(pollster::block_on(scope.pop()).is_none());
    }

    #[test]
    fn only_a_refused_allocation_counts_as_out_of_memory() {
        assert!(memory_refused(Some("Out of Memory"), None));
        assert!(memory_refused(
            None,
            Some("In Texture::create_view\n  Texture with 'hdr' label is invalid")
        ));
        assert!(memory_refused(Some("Out of Memory"), Some("anything")));
        assert!(!memory_refused(None, None));
        // a wrong descriptor is ours: trying again would never end
        assert!(!memory_refused(None, Some("In Device::create_texture\n  Invalid usage flags")));
        // nor is a shader the device does not take, nor what is made from
        // it (#3751: the impostors' module on Metal)
        let shader = "Validation Error\n\nCaused by:\n  In Device::create_shader_module, label = 'impostors'\n    \n    \
                      Shader validation error: Entry point fs_blend_once at Fragment is invalid\n     \
                      = Capability Capabilities(EARLY_DEPTH_TEST) is not supported\n";
        assert!(!memory_refused(None, Some(shader)));
        let pipeline = "Validation Error\n\nCaused by:\n  In Device::create_render_pipeline, label = 'impostor cards'\n    \
                        Error matching ShaderStages(VERTEX) shader requirements against the pipeline\n      \
                        ShaderModule with 'impostors' label is invalid\n";
        assert!(!memory_refused(None, Some(pipeline)));
        assert!(!memory_refused(None, Some("RenderPipeline with 'impostor cards' label is invalid")));
        assert!(!memory_refused(
            None,
            Some("In Device::create_texture\n  Sample count 3 is invalid")
        ));
        // an object refused for memory, whatever its label
        assert!(memory_refused(None, Some("Buffer with '' label is invalid")));
        assert!(memory_refused(None, Some("BindGroup with 'frame' label is invalid")));
    }

    #[test]
    fn a_repeated_message_is_written_once_then_counted() {
        let t0 = Instant::now();
        let mut log = LogThrottle::new(Duration::from_secs(10));
        assert_eq!(log.note("buffer invalid", t0).as_deref(), Some("buffer invalid"));
        for i in 1..=4123u64 {
            assert_eq!(log.note("buffer invalid", t0 + Duration::from_millis(i)), None);
        }
        // another message is not held back by the first
        assert_eq!(log.note("texture invalid", t0).as_deref(), Some("texture invalid"));
        let line = log.note("buffer invalid", t0 + Duration::from_secs(10)).expect("repeat line");
        assert_eq!(line, "buffer invalid (repeated 4124 times in the last 10 s)");
        assert_eq!(log.note("buffer invalid", t0 + Duration::from_secs(11)), None);
    }

    #[test]
    fn retries_wait_longer_after_each_failure_and_reset_on_success() {
        let t0 = Instant::now();
        let mut b = Backoff::default();
        assert!(b.ready(t0) && !b.waiting());
        b.failed(t0);
        assert!(!b.ready(t0 + Duration::from_millis(1999)));
        assert!(b.ready(t0 + Duration::from_secs(2)));
        b.failed(t0);
        assert!(!b.ready(t0 + Duration::from_secs(3)));
        assert!(b.ready(t0 + Duration::from_secs(4)));
        for _ in 0..10 {
            b.failed(t0);
        }
        assert!(b.ready(t0 + Duration::from_secs(30)));
        b.succeeded();
        assert!(b.ready(t0) && !b.waiting());
    }

    #[test]
    fn only_a_due_try_lengthens_the_wait() {
        let t0 = Instant::now();
        let mut b = Backoff::default();
        // the first failure starts the wait
        b.failed_try(t0);
        assert!(!b.ready(t0 + Duration::from_millis(1999)));
        assert!(b.ready(t0 + Duration::from_secs(2)));
        // tries before the 2 s are up (resizes) change nothing
        for ms in [100, 500, 1500, 1999] {
            b.failed_try(t0 + Duration::from_millis(ms));
        }
        assert!(b.ready(t0 + Duration::from_secs(2)));
        // the scheduled try at 2 s doubles the wait from then: next at 6 s
        let t2 = t0 + Duration::from_secs(2);
        b.failed_try(t2);
        assert!(!b.ready(t2 + Duration::from_millis(3999)));
        assert!(b.ready(t2 + Duration::from_secs(4)));
        b.succeeded();
        assert!(b.ready(t2) && !b.waiting());
    }

    #[test]
    fn a_required_first_use_refusal_stops_the_world_on_the_targets_wait() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut r = Refusals::default();
        assert!(!r.targets_due(t0));
        // RLVa's spheres refused mid-frame: the world stops, said once
        assert!(r.first_use(true, t0));
        assert!(!r.first_use(true, t0));
        assert!(r.targets && !r.targets_due(t0 + Duration::from_millis(1999)));
        assert!(r.targets_due(t0 + s(2)));
        // the due try remakes the render targets
        let t2 = t0 + s(2);
        r.targets_made();
        assert!(!r.targets);
        // the spheres refused again in the same frame: 4 s now, not 2, and
        // neither the world's return nor a second stop is said
        assert!(!r.first_use(true, t2));
        assert!(!r.settle());
        assert!(!r.targets_due(t2 + Duration::from_millis(3999)));
        assert!(r.targets_due(t2 + s(4)));
        // made at last and the frame went through: the next refusal of the
        // render targets starts at 2 s
        let t6 = t2 + s(4);
        r.targets_made();
        assert!(!r.first_use(false, t6));
        assert!(r.settle(), "the world's return is said once the frame goes through");
        assert!(!r.settle());
        assert!(r.targets_failed(t6));
        assert!(r.targets_due(t6 + s(2)));
        assert!(!r.targets_failed(t6 + s(1)));
    }

    /// #7166: the world was gone for 2 s after a photo on a full card.
    #[test]
    fn the_window_refused_as_a_photo_ends_is_tried_at_once() {
        let t0 = Instant::now();
        // (the Photo window's preview comes right after its photo)
        for pictures in [&[7][..], &[7, 0]] {
            let drawn = |r: &mut Refusals| pictures.iter().for_each(|&id| r.picture_drawn(id));
            let mut r = Refusals::default();
            drawn(&mut r);
            assert!(!r.picture_over(false) && !r.first_use_refused, "a photo with room");
            drawn(&mut r);
            r.targets_failed(t0);
            assert!(!r.targets_due(t0), "the wait of a refused set");
            assert!(r.picture_over(false));
            // the same set with the photo's gone, then without ray tracing
            // (`Backend::rebuild_targets`)
            let beside = std::mem::take(&mut r.first_use_refused);
            assert!(beside && !r.remake(beside), "the photo's may still have held the room");
            assert!(!r.picture_over(false) && !r.first_use_refused, "once");
        }
    }

    /// #7166: an outfit's preview is drawn every second: tried at once after
    /// each, a full card spent its frames on refused sets. A renderer waiting
    /// for its remake makes no targets: asked for, they were at every frame.
    #[test]
    fn the_window_refused_after_a_preview_or_before_a_remake_keeps_its_wait() {
        for (id, remake) in [(0, false), (7, true)] {
            let t0 = Instant::now();
            let mut r = Refusals::default();
            r.picture_drawn(id);
            r.targets_failed(t0);
            assert!(!r.picture_over(remake) && !r.first_use_refused);
            assert!(!r.targets_due(t0) && r.targets_due(t0 + Duration::from_secs(2)));
        }
    }

    #[test]
    fn ray_tracing_gives_way_only_to_what_is_refused_with_the_old_targets_gone() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut r = Refusals::default();
        // ray tracing comes back: its set is made beside the one before it
        assert!(!r.remake(false));
        r.targets_made();
        // RLVa's spheres refused beside both: the same set once more, with
        // that one let go
        r.first_use(true, t0);
        assert!(!r.settle(), "the frame that found it is lost");
        assert!(!r.remake(true), "the targets before may still hold the room");
        r.targets_made();
        // made this time: the frame goes through, and ray tracing stays
        assert!(!r.first_use(false, t0));
        assert!(r.settle());
        // the same at a later resize: again one try of the same set, no more
        assert!(!r.remake(false));
        r.targets_made();
        r.first_use(true, t0 + s(60));
        assert!(!r.settle());
        assert!(!r.remake(true));
        r.targets_made();
        r.first_use(true, t0 + s(60));
        assert!(!r.settle());
        assert!(r.remake(true), "refused with the targets before gone");
        r.targets_made();
        // no room without ray tracing either: due after 2 s, as after a first
        // refusal
        r.first_use(true, t0 + s(60));
        assert!(!r.targets_due(t0 + s(61)));
        assert!(r.targets_due(t0 + s(62)));
        // the set itself was refused and made with the one before gone
        // (`Backend::make_room`): nothing more would come back
        let mut r = Refusals::default();
        assert!(!r.remake(false));
        r.alone = true;
        r.targets_made();
        r.first_use(true, t0);
        assert!(!r.settle());
        assert!(r.remake(true));
        // a set made since beside another one says nothing of it
        r.alone = true;
        r.targets_made();
        assert!(!r.remake(false));
        r.first_use(true, t0);
        assert!(!r.remake(true));
    }

    #[test]
    fn the_needed_targets_refused_are_counted() {
        assert_eq!(parse_needed("1"), Some((1, Duration::ZERO)));
        assert_eq!(parse_needed(" 2 , 20 "), Some((2, Duration::from_secs(20))));
        assert_eq!(parse_needed(""), None);
        assert_eq!(parse_needed("2,soon"), None);
    }

    #[test]
    fn fine_ocean_refusal_leaves_the_world_and_film_shutter_available() {
        let now = Instant::now();
        let mut r = Refusals::default();
        assert!(r.fine_ocean(true, now));
        assert!(!r.targets);
        assert!(!r.fine_ocean_ready(now, Duration::from_secs(60)));
        assert!(r.extras_ready(now));
        assert!(r.water_copy_ready(now));
        let retry = now + Duration::from_secs(2);
        assert!(r.extra(true, retry));
        assert!(r.fine_ocean_ready(retry, Duration::from_secs(60)));
        assert!(!r.fine_ocean(false, retry));
        assert!(!r.extras_ready(retry));
    }

    #[test]
    fn fine_ocean_waits_after_required_targets_recover() {
        let now = Instant::now();
        let quiet = Duration::from_secs(60);
        let mut r = Refusals::default();
        r.fine_ocean(true, now);
        let retry = now + Duration::from_secs(2);
        assert!(r.fine_ocean_ready(retry, quiet));
        r.targets_failed(retry);
        r.targets_made();
        r.settle();
        assert!(!r.fine_ocean_ready(retry, quiet));
        let later = retry + Duration::from_secs(5);
        r.first_use(true, later);
        r.targets_made();
        r.settle();
        assert!(!r.fine_ocean_ready(retry + quiet, quiet));
        assert!(r.fine_ocean_ready(later + quiet, quiet));
    }

    #[test]
    fn the_water_copy_waits_apart_from_the_other_extras() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut r = Refusals::default();
        // the copy refused: it waits, the other extras do not
        assert!(r.water_copy(true, t0), "said the first time");
        assert!(!r.water_copy_ready(t0 + s(1)));
        assert!(r.extras_ready(t0 + s(1)));
        // an extra refused: the copy's wait is its own
        assert!(r.extra(true, t0 + s(1)));
        assert!(!r.extras_ready(t0 + s(2)));
        assert!(r.water_copy_ready(t0 + s(2)));
        // refused again when due: not said again, the wait doubles
        assert!(!r.water_copy(true, t0 + s(2)));
        assert!(!r.water_copy_ready(t0 + s(5)));
        assert!(r.water_copy_ready(t0 + s(6)));
        // made: no wait left
        assert!(!r.water_copy(false, t0 + s(6)));
        assert!(r.water_copy_ready(t0 + s(6)));
    }

    #[test]
    fn the_atlas_and_the_probes_each_wait_on_their_own() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut r = Refusals::default();
        // the atlas refused: only it waits
        assert!(r.shadow_atlas(true, t0), "said the first time");
        assert!(!r.shadow_atlas_ready(t0 + s(1)));
        assert!(r.probes_ready(t0 + s(1)));
        assert!(r.extras_ready(t0 + s(1)));
        // the probes refused: the extras still do not wait
        assert!(r.probes(true, t0 + s(1)));
        assert!(!r.probes_ready(t0 + s(2)));
        assert!(r.shadow_atlas_ready(t0 + s(2)));
        assert!(r.extras_ready(t0 + s(2)));
        // an extra made does not end the wait of either
        assert!(!r.extra(false, t0 + s(2)));
        assert!(!r.probes_ready(t0 + s(2)));
    }

    #[test]
    fn a_refused_blend_order_does_not_stop_the_world() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let quiet = s(60);
        let mut r = Refusals::default();
        for exact in [true, false] {
            assert!(r.blend_ready(exact, t0, quiet));
            assert!(r.blend(exact, true, t0), "said the first time");
            assert!(!r.targets && !r.settle(), "the world is drawn without it");
            assert!(!r.blend_ready(exact, t0 + s(1), quiet));
        }
        // each waits on its own: the copy of the depth made does not have
        // the exact order asked for sooner
        assert!(!r.blend(true, true, t0 + s(2)));
        assert!(!r.blend(false, false, t0 + s(2)));
        assert!(r.blend_ready(false, t0 + s(3), quiet));
        assert!(!r.blend_ready(true, t0 + s(5), quiet) && r.blend_ready(true, t0 + s(6), quiet));
        // nor do the other extras wait for them
        assert!(r.extras_ready(t0 + s(3)) && r.water_copy_ready(t0 + s(3)));
        // a required target refused goes first
        r.first_use(true, t0 + s(10));
        r.targets_made();
        assert!(!r.blend_ready(true, t0 + s(69), quiet) && r.blend_ready(true, t0 + s(70), quiet));
    }

    /// #7166: in a window too large for the exact order, never refused it,
    /// the line that it waits was written every frame for a minute.
    #[test]
    fn the_exact_order_says_once_that_it_waits_and_never_in_a_window_too_large_for_it() {
        let max = 1 << 31;
        let said = |size: (u32, u32), ready: bool| {
            let mut r = Refusals::default();
            let refused = crate::blend_exact::out_of_memory(false, size, max);
            let said = (0..3).filter(|_| r.exact_outcome(refused, ready)).count();
            assert_eq!(r.exact_refused, refused);
            said
        };
        assert_eq!(said((7680, 4320), false), 0, "too large: nothing was refused");
        assert_eq!(said((3840, 2160), false), 1);
        assert_eq!(said((3840, 2160), true), 0, "its own refusal is said by `blend`");

        // made again, the next wait is said too
        let mut r = Refusals::default();
        assert!(r.exact_outcome(true, false));
        assert!(!r.exact_outcome(false, true) && !r.exact_refused);
        assert!(r.exact_outcome(true, false));
    }

    /// #7166: a photo that did not fit left the window without the exact
    /// order for a minute, with room for it all along.
    #[test]
    fn a_photo_refused_does_not_keep_the_window_from_its_blend_order() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let quiet = s(60);
        let mut r = Refusals::default();
        for exact in [true, false] {
            r.photo = true;
            r.targets_failed(t0);
            r.first_use(true, t0);
            r.photo = false;
            r.targets_made();
            assert!(r.blend_ready(exact, t0, quiet), "with the window's next frame");
            // the window's own wait is none of the photo's
            r.blend(exact, true, t0);
            assert!(!r.blend_ready(exact, t0 + s(1), quiet) && r.blend_ready(exact, t0 + s(2), quiet));
        }
        assert!(!r.required_quiet(t0 + s(59), quiet), "the water's copy waits as before");
        // the window's targets refused after it: they go first
        r.targets_failed(t0 + s(5));
        r.targets_made();
        assert!(!r.blend_ready(true, t0 + s(64), quiet) && r.blend_ready(true, t0 + s(65), quiet));
        // and a renderer made in this one's place knows of it
        let mut fresh = Refusals::default();
        fresh.keep_required(&r);
        assert!(!fresh.blend_ready(true, t0 + s(64), quiet) && fresh.blend_ready(true, t0 + s(65), quiet));
    }

    #[test]
    fn a_large_extra_waits_after_a_required_refusal() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut r = Refusals::default();
        assert!(r.required_quiet(t0, s(60)), "nothing refused yet");
        // a required target refused, then made: the quiet runs from the refusal
        r.first_use(true, t0);
        r.targets_made();
        assert!(!r.required_quiet(t0 + s(59), s(60)));
        assert!(r.required_quiet(t0 + s(60), s(60)));
        // the render targets refused (a resize) start it again
        r.targets_failed(t0 + s(70));
        assert!(!r.required_quiet(t0 + s(100), s(60)));
        assert!(r.required_quiet(t0 + s(130), s(60)));
        // an extra's refusal does not
        r.extra(true, t0 + s(140));
        assert!(r.required_quiet(t0 + s(140), s(60)));
        // a renderer made in its place keeps the last one
        let mut fresh = Refusals::default();
        fresh.keep_required(&r);
        assert!(!fresh.required_quiet(t0 + s(100), s(60)));
        assert!(fresh.required_quiet(t0 + s(130), s(60)));
    }

    #[test]
    fn the_atlas_and_the_probes_let_the_targets_and_a_capture_go_first() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut r = Refusals::default();
        // both refused, their waits over
        r.shadow_atlas(true, t0);
        r.probes(true, t0);
        assert!(r.shadow_atlas_ready(t0 + s(5)) && r.probes_ready(t0 + s(5)));
        let ready = |r: &Refusals, at, capturing, shrinks| r.late_sets_ready(t0 + s(at), s(60), capturing, shrinks);
        assert!(ready(&r, 5, false, false));
        // a resize whose targets are refused, then made in the room the old
        // ones left: that room stays theirs for the whole quiet
        r.targets_failed(t0 + s(5));
        assert!(!ready(&r, 5, false, false));
        // (still refused after a minute without a frame: the targets first)
        assert!(!ready(&r, 300, false, false));
        // a smaller set gives them room: it does not wait for them
        assert!(ready(&r, 5, false, true));
        r.targets_made();
        assert!(!ready(&r, 64, false, false));
        assert!(ready(&r, 65, false, false));
        // a long film holds them, and they are due at once after it
        assert!(!ready(&r, 3600, true, false) && !ready(&r, 3600, true, true));
        assert!(ready(&r, 3600, false, false));
        assert!(r.shadow_atlas_ready(t0 + s(3600)) && r.probes_ready(t0 + s(3600)));
    }

    #[test]
    fn the_injected_failure_may_start_late_and_end_after_a_while() {
        let now = Instant::now();
        let s = Duration::from_secs;
        let oom = |bytes, from, until| Some(InjectedOom { bytes, from, until });
        assert_eq!(parse_oom("64", now), oom(64 << 20, None, None));
        assert_eq!(parse_oom(" 0 , 30 ", now), oom(0, None, Some(now + s(30))));
        // from 60 s, for 20 s
        let late = parse_oom("1,20,60", now).expect("parsed");
        assert_eq!(
            late,
            InjectedOom {
                bytes: 1 << 20,
                from: Some(now + s(60)),
                until: Some(now + s(80))
            }
        );
        assert!(!late.active(now + s(59)));
        assert!(late.active(now + s(60)) && late.active(now + s(79)));
        assert!(!late.active(now + s(80)));
        assert_eq!(parse_oom("64,soon", now), None);
        assert_eq!(parse_oom("64,1,2,3", now), None);
        assert_eq!(parse_oom("lots", now), None);
    }

    #[test]
    fn the_refused_levels_last_their_window_of_every_size() {
        let now = Instant::now();
        let s = Duration::from_secs;
        let w = parse_blas_oom(" 10 ", now).expect("parsed");
        assert_eq!(
            w,
            InjectedOom {
                bytes: 0,
                from: None,
                until: Some(now + s(10))
            }
        );
        assert!(w.active(now) && !w.active(now + s(10)));
        // from 5 s, for 10 s
        let late = parse_blas_oom("10,5", now).expect("parsed");
        assert!(!late.active(now + s(4)) && late.active(now + s(5)) && !late.active(now + s(15)));
        // a window is required: refused for the whole run, nothing would
        // show the return of the memory
        assert_eq!(parse_blas_oom("", now), None);
        assert_eq!(parse_blas_oom("soon", now), None);
        assert_eq!(parse_blas_oom("1,2,3", now), None);
    }

    /// A refused level's sizes are ones wgpu refuses: an index count and
    /// its format never both or neither.
    #[test]
    fn the_injected_level_sizes_are_refused_by_wgpu() {
        let size = |indexed: bool| wgpu::BlasTriangleGeometrySizeDescriptor {
            vertex_format: wgpu::VertexFormat::Float32x3,
            vertex_count: 3,
            index_format: indexed.then_some(wgpu::IndexFormat::Uint16),
            index_count: indexed.then_some(3),
            flags: wgpu::AccelerationStructureGeometryFlags::OPAQUE,
        };
        let sizes = wgpu::BlasGeometrySizeDescriptors::Triangles {
            descriptors: vec![size(true), size(false)],
        };
        let wgpu::BlasGeometrySizeDescriptors::Triangles { descriptors } = refused_sizes(sizes) else {
            panic!("triangles stay triangles");
        };
        assert!(descriptors.iter().all(|d| d.index_count.is_some() != d.index_format.is_some()));
    }

    #[test]
    fn a_refused_extra_waits_without_stopping_the_world() {
        let t0 = Instant::now();
        let mut r = Refusals::default();
        assert!(r.extras_ready(t0));
        assert!(r.extra(true, t0));
        assert!(!r.targets, "the world goes on without the extra");
        assert!(!r.extras_ready(t0 + Duration::from_secs(1)));
        // said once while waiting
        assert!(!r.extra(true, t0 + Duration::from_secs(1)));
        assert!(r.extras_ready(t0 + Duration::from_secs(2)));
        assert!(!r.extra(false, t0 + Duration::from_secs(2)));
        assert!(r.extras_ready(t0 + Duration::from_secs(2)));
        // the render targets' success does not touch the extras' wait
        r.extra(true, t0);
        r.targets_made();
        assert!(!r.extras_ready(t0 + Duration::from_secs(1)));
    }

    #[test]
    fn an_extra_refused_long_after_its_wait_starts_again() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut r = Refusals::default();
        assert!(r.extra(true, t0));
        // retried when due, refused again: still the same episode
        assert!(!r.extra(true, t0 + s(2)));
        assert!(!r.extras_ready(t0 + s(5)), "the wait doubled to 4 s");
        // no extra needed for a minute, then refused: said again, 2 s wait
        assert!(r.extra(true, t0 + s(66)));
        assert!(!r.extras_ready(t0 + s(67)));
        assert!(r.extras_ready(t0 + s(68)));
    }

    #[test]
    fn a_refusal_right_after_a_success_keeps_lengthening_the_wait() {
        let t0 = Instant::now();
        let mut b = Backoff::default();
        b.failed(t0);
        // the set made at 2 s, the blend depth refused in the same frame
        let t2 = t0 + Duration::from_secs(2);
        b.made();
        assert!(b.ready(t2) && !b.waiting());
        b.failed(t2);
        assert!(!b.ready(t2 + Duration::from_millis(3999)));
        assert!(b.ready(t2 + Duration::from_secs(4)));
        // the frame ends while waiting: the wait stays
        b.settle();
        let t6 = t2 + Duration::from_secs(4);
        b.made();
        b.failed(t6);
        assert!(!b.ready(t6 + Duration::from_millis(7999)));
        // up to 30 s, never back to 2 s
        let mut t = t6;
        for _ in 0..6 {
            t += Duration::from_secs(30);
            b.made();
            b.failed(t);
        }
        assert!(!b.ready(t + Duration::from_millis(29_999)));
        assert!(b.ready(t + Duration::from_secs(30)));
        // a frame that went through: the next failure starts at 2 s again
        b.made();
        b.settle();
        b.failed(t);
        assert!(b.ready(t + Duration::from_secs(2)));
    }

    #[test]
    fn a_failed_growth_tries_halfway_sizes_down_to_what_is_needed() {
        // 2 M elements, doubled to 4 M, a mesh of 100 k
        let sizes = fallback_capacities(2_000_000, 100_000, 4_000_000, 1);
        assert_eq!(sizes.first(), Some(&4_000_000));
        assert_eq!(sizes.last(), Some(&2_100_000));
        assert!(sizes.windows(2).all(|w| w[0] > w[1]));
        assert!(sizes.len() <= 6, "{sizes:?}");
        // even index counts stay even
        assert!(fallback_capacities(10, 3, 40, 2).iter().all(|c| c % 2 == 0));
        assert_eq!(fallback_capacities(10, 3, 40, 2).last(), Some(&14));
        // nothing when even the wish does not hold the need
        assert!(fallback_capacities(100, 50, 120, 1).is_empty());
    }

    #[test]
    fn growth_ahead_keeps_a_margin_of_the_budget() {
        const MB: u64 = 1 << 20;
        // 23.4 GB budget, 21 GB used: 2.37 GB free less a 2.34 GB margin
        assert_eq!(ahead_allowance(23_370 * MB, 21_000 * MB), 33 * MB);
        assert_eq!(ahead_allowance(23_370 * MB, 22_000 * MB), 0);
        // half used: the free part less a tenth of the budget
        assert_eq!(ahead_allowance(20_000 * MB, 10_000 * MB), 8_000 * MB);
        // a small card keeps at least 512 MB
        assert_eq!(ahead_allowance(2_000 * MB, 1_000 * MB), 488 * MB);
        assert_eq!(ahead_allowance(1_000 * MB, 2_000 * MB), 0);
    }

    /// A buffer the device cannot make comes back as an error, not as an
    /// invalid buffer (and nothing reaches the uncaptured error handler).
    /// Needs a GPU: `cargo test --workspace refused_buffer -- --ignored`.
    #[test]
    #[ignore]
    fn a_refused_buffer_is_an_error_not_an_invalid_buffer() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (device, _queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        let uncaught = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        let seen = uncaught.clone();
        device.on_uncaptured_error(std::sync::Arc::new(move |_| {
            seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }));
        let desc = |size| wgpu::BufferDescriptor {
            label: Some("probe"),
            size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        };
        assert!(try_buffer(&device, &desc(1 << 20)).is_ok());
        // larger than the device allows: refused
        let too_big = device.limits().max_buffer_size.saturating_mul(2);
        let err = try_buffer(&device, &desc(too_big)).expect_err("refused");
        assert!(!err.is_empty());
        assert_eq!(uncaught.load(std::sync::atomic::Ordering::Relaxed), 0);
    }

    /// The probe of `try_buffer`: a buffer whose creation failed without a
    /// word (its error swallowed here, as wgpu does when it files a failed
    /// allocation as a lost device) is caught by the probe alone; a valid
    /// buffer is left as it was (the probe's clear never reaches the GPU)
    /// and the probe costs microseconds. Needs a GPU:
    /// `cargo test --workspace invalid_buffers_are_seen -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn invalid_buffers_are_seen_and_valid_ones_untouched() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        let desc = |size| wgpu::BufferDescriptor {
            label: Some("probe"),
            size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        };
        let probed = |buffer: &wgpu::Buffer| {
            let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
            probe(&device, buffer);
            pollster::block_on(scope.pop())
        };
        // an invalid buffer whose creation error nobody saw
        let silent = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let bad = device.create_buffer(&desc(device.limits().max_buffer_size.saturating_mul(2)));
        assert!(pollster::block_on(silent.pop()).is_some(), "the creation did fail");
        let seen = probed(&bad).expect("the probe sees the invalid buffer");
        assert!(reason(&seen.to_string()).contains("invalid"), "{seen}");
        // a valid buffer: no error, and its content stays
        let good = device.create_buffer(&desc(256));
        queue.write_buffer(&good, 0, &[7u8; 16]);
        queue.submit([]);
        let t0 = Instant::now();
        for _ in 0..1000 {
            assert!(probed(&good).is_none());
        }
        let per_probe = t0.elapsed() / 1000;
        eprintln!("probe of a valid buffer: {per_probe:?}");
        assert!(per_probe < Duration::from_millis(1), "{per_probe:?}");
        let read = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("read back"),
            size: crate::readback::readback_size(16),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        enc.copy_buffer_to_buffer(&good, 0, &read, 0, 16);
        queue.submit([enc.finish()]);
        read.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let bytes = read.slice(..).get_mapped_range().expect("mapped");
        assert_eq!(&bytes[..], &[7u8; 16], "the probe's clear never ran");
    }

    /// `try_buffer_init`, the staging of a photo's later rounds (#4845): a
    /// buffer made is filled with what was given, and one a lost device
    /// refuses is an error, where wgpu's `create_buffer_init` panicked.
    /// Needs a GPU: `cargo test --workspace a_staged_buffer -- --ignored`.
    #[test]
    #[ignore]
    fn a_staged_buffer_is_filled_or_refused_without_a_panic() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("GPU device");
        device.on_uncaptured_error(std::sync::Arc::new(|_| {}));
        let bytes: Vec<u8> = (0..24u8).collect();
        let staged = try_buffer_init(&device, "staged", &bytes, wgpu::BufferUsages::COPY_SRC).expect("made");
        let read = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("read back"),
            size: crate::readback::readback_size(24),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        enc.copy_buffer_to_buffer(&staged, 0, &read, 0, 24);
        queue.submit([enc.finish()]);
        read.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        assert_eq!(&read.slice(..).get_mapped_range().expect("mapped")[..], &bytes[..]);
        // the device gone, as after a driver reset
        device.destroy();
        let refused = try_buffer_init(&device, "staged", &bytes, wgpu::BufferUsages::COPY_SRC);
        assert!(refused.is_err(), "a lost device gives no buffer to copy from");
    }

    #[test]
    fn the_reason_of_a_wgpu_error_is_its_last_line() {
        let text = "Validation Error\n\nCaused by:\n  In Queue::write_buffer\n    Buffer with 'vertex arena' label is invalid\n";
        assert_eq!(reason(text), "Buffer with 'vertex arena' label is invalid");
        assert_eq!(reason("Out of Memory"), "Out of Memory");
    }

    /// An error a nested scope caught and kept for itself (renderer.rs
    /// `make_pipeline_folded`) reaches the enclosing [`scoped_error`] through
    /// [`note_caught_error`], and not without it: the folded sets and the
    /// shader reloads are refused on it.
    #[test]
    fn an_error_a_nested_scope_kept_reaches_the_enclosing_one() {
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            return;
        };
        let Ok((device, _queue)) = pollster::block_on(adapter.request_device(&Default::default())) else {
            return;
        };
        // (a buffer wgpu refuses: mapped for writing and bound as storage)
        let refused = |tell: bool| {
            let inner = device.push_error_scope(wgpu::ErrorFilter::Validation);
            let _buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("nested refusal"),
                size: 16,
                usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            });
            let caught = pollster::block_on(inner.pop());
            assert!(caught.is_some(), "wgpu refuses the buffer");
            if tell && let Some(e) = &caught {
                note_caught_error(crate::main_thread::error_text(e));
            }
        };
        let ((), hidden) = scoped_error(&device, || refused(false));
        assert_eq!(hidden, None, "the nested scope hides the error from the enclosing one");
        let ((), told) = scoped_error(&device, || refused(true));
        assert!(
            told.is_some_and(|e| e.contains("nested refusal")),
            "the error is told to the enclosing scope"
        );
        // (outside any scope: nothing to tell, nothing kept for the next one)
        note_caught_error("outside".to_owned());
        let ((), none) = scoped_error(&device, || ());
        assert_eq!(none, None);
    }
}
