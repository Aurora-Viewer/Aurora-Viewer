//! Opt-in loopback transport for the Blender add-on. The socket, parsing and
//! mesh encoding live on a dedicated thread; the frame takes only the latest
//! complete snapshot. Session state is deliberately never persisted.

mod addon;
mod demo;
pub mod fit_lab;
mod geometry;
pub(crate) mod import;
mod installer;
mod links;
pub mod objects;
pub mod protocol;
pub(crate) mod shape;
pub(crate) mod staging;
#[cfg(test)]
mod tests;
mod thumbnail;
mod token;
mod transport;
mod ui;
pub(crate) use ui::demo_size;

pub use demo::fixture as demo_fixture;
pub use demo::repaint_fixture as demo_repaint_fixture;
pub use demo::sleeves_fixture as demo_sleeves_fixture;
pub use demo::static_fixture as demo_static_fixture;
pub use demo::warnings_fixture as demo_warnings_fixture;
pub(crate) use installer::{Removal as AddonRemoval, remove_everywhere as remove_addon_everywhere};
pub(crate) use token::folder as token_folder;

use parking_lot::Mutex;
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use uuid::Uuid;

pub const DEFAULT_PORT: u16 = 17655;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Tab {
    #[default]
    Objects,
    Avatar,
    Setup,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SourceState {
    #[default]
    Visible,
    Hidden,
    Removed,
}

/// The program the plug-in runs in, as it names itself when it connects
/// (Blender plug-in 0.17.1, Maya plug-in 0.5.2); an older plug-in names none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub app: App,
    /// The first two numbers of its version: "4.5", "2025".
    pub version: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum App {
    Blender,
    Maya,
}

impl Program {
    /// The program from the plug-in's `client` value, or none when it is not
    /// one we know or its version is not a short run of numbers and dots:
    /// the window only shows what it can trust.
    pub(crate) fn parse(value: &serde_json::Value) -> Option<Self> {
        let app = match value.get("app")?.as_str()? {
            "blender" => App::Blender,
            "maya" => App::Maya,
            _ => return None,
        };
        let version = value.get("version")?.as_str()?;
        let parts: Vec<&str> = version.split('.').collect();
        if parts.len() > 4
            || parts
                .iter()
                .any(|part| part.is_empty() || part.len() > 4 || !part.bytes().all(|b| b.is_ascii_digit()))
        {
            return None;
        }
        // as numbers: "04" is 4
        let numbers: Vec<String> = parts[..parts.len().min(2)]
            .iter()
            .map(|part| part.parse::<u16>().map(|n| n.to_string()))
            .collect::<Result<_, _>>()
            .ok()?;
        Some(Self {
            app,
            version: numbers.join("."),
        })
    }
}

#[derive(Default)]
pub struct Status {
    pub connected: bool,
    /// The add-on names the snapshot revision of the levels it prepares
    /// (`import-revision` in its features).
    pub import_revision: bool,
    /// The program of the plug-in connected, when it named one.
    pub program: Option<Program>,
    pub shape_capable: bool,
    pub shape_apply_capable: bool,
    pub import_capable: bool,
    pub received: u64,
    pub error: Option<String>,
}

#[derive(Default)]
pub(crate) struct Shared {
    pub stop: AtomicBool,
    /// The connection being served, to end it from another thread (`close`).
    pub stream: Mutex<Option<std::net::TcpStream>>,
    /// Counts the add-on's connections: snapshots and levels name the one
    /// they came over.
    pub session: std::sync::atomic::AtomicU64,
    pub status: Mutex<Status>,
    /// Replaced under the `staging` lock: it holds images staged for that
    /// device only.
    pub latest: Mutex<Option<protocol::Prepared>>,
    pub staging: Mutex<staging::Staging>,
    pub shape: Mutex<Option<shape::Outgoing>>,
    pub shape_ack: Mutex<Option<(Uuid, Option<String>)>>,
    pub shape_cancel: Mutex<Option<Uuid>>,
    pub import_request: Mutex<Option<import::Request>>,
    pub import_expected: Mutex<Option<import::Request>>,
    pub import_result: Mutex<Option<(Uuid, Result<import::Bundle, String>)>>,
}

impl Shared {
    /// Tells the listener thread to stop, and ends what it may wait for: a
    /// large reply the add-on does not read kept the port up to its time
    /// limit, so a preview started again at once could not open it.
    pub fn close(&self) {
        self.stop.store(true, Ordering::Release);
        if let Some(stream) = self.stream.lock().take() {
            // (an error: the add-on is gone already)
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    }
}

struct Server {
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
    // Dropped with the server: the add-on can no longer connect once
    // stopped. Only the transport tests run without one.
    _token: Option<token::File>,
}
impl Drop for Server {
    fn drop(&mut self) {
        self.shared.close();
    }
}

pub struct Live {
    pub open: bool,
    pub(super) tab: Tab,
    /// The Objects tab's search, order and filter.
    view: ui::ListView,
    pub port: u16,
    server: Option<Server>,
    /// The listener threads of the previews stopped, until they end: a quit
    /// waits for them too (`close_for_exit`).
    closing: Vec<std::thread::JoinHandle<()>>,
    pub error: Option<String>,
    pub revision: Option<u64>,
    pub triangles: usize,
    /// Render-only objects in a namespace that cannot address a simulator prim.
    pub objects: Vec<Uuid>,
    pub assets: Vec<Uuid>,
    pub clear: bool,
    pub demo_started: bool,
    pub snapshot: Option<protocol::Prepared>,
    pub owner: Option<Uuid>,
    pub addon: addon::Addon,
    pub maya_addon: addon::Addon,
    pub shape: shape::State,
    pub import: import::State,
    pub(super) installer: installer::Installer,
    pub(super) installer_scan: bool,
    pub(super) installer_choose: bool,
    pub(super) installer_target: Option<std::path::PathBuf>,
    pub save_addon: bool,
    pub save_maya_addon: bool,
    pub start_requested: bool,
    pub states: HashMap<Uuid, SourceState>,
    pub selected: Option<Uuid>,
    pub upload_requested: Option<Uuid>,
    pub placements: HashMap<Uuid, objects::Placement>,
    pub instances: HashMap<(Uuid, usize), Uuid>,
    pub object_action: Option<(Uuid, objects::Action)>,
    pub edit_linked: bool,
    pub world_origin: Option<(u32, u32)>,
    pub next_local_id: u32,
    pub attach_choices: Vec<(u8, bool, String)>,
    pub placement_dirty: HashSet<Uuid>,
    /// The Avatar tab's elbow and knee bend, while the preview runs.
    pub bend: crate::scene::anim::PreviewBend,
    /// The Avatar tab's Fit lab (`fit_lab.rs`).
    pub fit: fit_lab::FitLab,
    /// When each source last changed (`PreparedSource::digest`), and when
    /// the last snapshot came: the cards' and the status line's times.
    pub changed: HashMap<Uuid, (u64, std::time::Instant)>,
    pub received_at: Option<std::time::Instant>,
    /// The cards' live thumbnails (`thumbnail.rs`).
    thumbnails: thumbnail::Thumbnails,
    /// The Objects tab's row opened in place, on its Quick look, and the
    /// camera of that view.
    quick_look: Option<Uuid>,
    quick_view: aurora_render::preview::View,
    /// Quick look's pose: the Avatar tab's bend it was made for (degrees),
    /// and the skeleton bent (`thumbnail::bent_pose`).
    quick_pose: ((u32, u32), Option<aurora_render::preview::Pose>),
    /// The last placement change, while its Undo toast shows.
    pub undo: Option<objects::Undo>,
    /// Set by the toast's Undo; applied with the frame's placement changes.
    pub undo_requested: bool,
    /// Reduce animations: the thumbnails' update sweep stands still.
    pub still: bool,
    /// Demo: the revision received last, when and at which frame, until all
    /// its objects are drawn (the `drawn … after it arrived` log line).
    pub arrival: Option<(u64, std::time::Instant, u64)>,
    /// Images of the snapshot staged again from their pixels on a job
    /// (`restage_missing`), and the pool they were staged in.
    restaging: Option<staging::Restaging>,
}
impl Default for Live {
    fn default() -> Self {
        Self {
            open: false,
            tab: Tab::Objects,
            view: Default::default(),
            port: DEFAULT_PORT,
            server: None,
            closing: Vec::new(),
            error: None,
            revision: None,
            triangles: 0,
            objects: Vec::new(),
            assets: Vec::new(),
            clear: false,
            demo_started: false,
            snapshot: None,
            owner: None,
            addon: Default::default(),
            maya_addon: addon::Addon::maya(),
            shape: Default::default(),
            import: Default::default(),
            installer: Default::default(),
            installer_scan: false,
            installer_choose: false,
            installer_target: None,
            save_addon: false,
            save_maya_addon: false,
            start_requested: false,
            states: HashMap::new(),
            selected: None,
            upload_requested: None,
            placements: HashMap::new(),
            instances: HashMap::new(),
            object_action: None,
            edit_linked: false,
            world_origin: None,
            next_local_id: 1,
            attach_choices: Vec::new(),
            placement_dirty: HashSet::new(),
            bend: Default::default(),
            fit: Default::default(),
            changed: HashMap::new(),
            received_at: None,
            thumbnails: Default::default(),
            quick_look: None,
            quick_view: Default::default(),
            quick_pose: ((0, 0), None),
            undo: None,
            undo_requested: false,
            still: false,
            arrival: None,
            restaging: None,
        }
    }
}
impl Live {
    /// Whether the plug-in is connected now.
    pub fn connected(&self) -> bool {
        self.server.as_ref().is_some_and(|server| server.shared.status.lock().connected)
    }
    /// The connected add-on names the snapshot revision of the levels it
    /// prepares (`import-revision`).
    pub fn names_revisions(&self) -> bool {
        self.server.as_ref().is_some_and(|server| {
            let status = server.shared.status.lock();
            status.connected && status.import_revision
        })
    }
    pub(crate) fn shape_connection(&self) -> Result<Arc<Shared>, String> {
        let shared = self
            .server
            .as_ref()
            .map(|server| &server.shared)
            .filter(|shared| shared.status.lock().connected)
            .ok_or_else(|| aurora_i18n::tr!("livemesh-shape-connect").to_owned())?;
        if !shared.status.lock().shape_capable {
            return Err(aurora_i18n::tr!("livemesh-shape-update-plugin").into());
        }
        Ok(shared.clone())
    }

    pub(crate) fn shape_apply_connection(&self) -> Result<Arc<Shared>, String> {
        let shared = self.shape_connection()?;
        if !shared.status.lock().shape_apply_capable {
            return Err(aurora_i18n::tr!("livemesh-shape-update-apply").into());
        }
        Ok(shared)
    }
    pub fn state(&self, id: Uuid) -> SourceState {
        self.states.get(&id).copied().unwrap_or_default()
    }

    pub fn set_state(&mut self, id: Uuid, state: SourceState) {
        self.states.insert(id, state);
        self.revision = None;
        if state == SourceState::Removed && self.selected == Some(id) {
            self.selected = None;
        } else if state == SourceState::Visible && self.selected.is_none() {
            self.selected = Some(id);
        }
    }

    pub fn receive(&mut self, snapshot: protocol::Prepared) -> Option<protocol::Prepared> {
        self.states.retain(|id, _| snapshot.sources.iter().any(|source| source.id == *id));
        let now = std::time::Instant::now();
        self.received_at = Some(now);
        self.changed.retain(|id, _| snapshot.sources.iter().any(|source| source.id == *id));
        for source in &snapshot.sources {
            match self.changed.get_mut(&source.id) {
                Some(entry) if entry.0 == source.digest => {}
                Some(entry) => *entry = (source.digest, now),
                None => {
                    self.changed.insert(source.id, (source.digest, now));
                }
            }
        }
        // Pausing a Blender entry temporarily omits it from the wire. Keep a
        // bounded session history so resuming cannot rez a detached source.
        self.placements
            .retain(|id, _| !snapshot.sources.iter().any(|source| source.id == *id && source.rigged()));
        if self.placements.len() > 512 {
            self.placements
                .retain(|id, _| snapshot.sources.iter().any(|source| source.id == *id));
        }
        if self
            .selected
            .is_none_or(|id| !snapshot.sources.iter().any(|s| s.id == id) || self.state(id) == SourceState::Removed)
        {
            self.selected = snapshot
                .sources
                .iter()
                .find(|s| self.state(s.id) != SourceState::Removed)
                .map(|s| s.id);
        }
        self.revision = None;
        self.snapshot.replace(snapshot)
    }

    /// The GPU device is lost (app/gpu_recovery.rs): what was staged for it
    /// is given up, so that nothing here keeps it (the listener at most until
    /// the snapshot it prepares is done). A snapshot Blender sends
    /// meanwhile, or whose images were being staged, is asked again
    /// (`STAGING_BUSY`).
    pub fn forget_gpu(&mut self) {
        self.revision = None;
        self.restaging = None;
        for image in self.snapshot.iter_mut().flat_map(|snapshot| &mut snapshot.images) {
            image.staged = None;
        }
        if let Some(server) = &self.server {
            let mut staging = server.shared.staging.lock();
            staging.forget_gpu();
            for image in server.shared.latest.lock().iter_mut().flat_map(|snapshot| &mut snapshot.images) {
                image.staged = None;
            }
        }
    }

    /// On the new device of a GPU recovery: the images of the snapshot shown,
    /// and of one received and not shown yet, are staged again from the
    /// pixels kept with them into `pool`, and the snapshot is installed again
    /// at the next frame; nothing is asked of Blender. The listener then
    /// stages the next snapshots in `pool` too.
    pub fn gpu_reset(&mut self, pool: Option<Arc<aurora_render::StagingPool>>) {
        self.revision = None;
        let mut done = HashMap::new();
        if let Some(snapshot) = self.snapshot.as_mut() {
            staging::restage(&mut snapshot.images, pool.as_deref(), &mut done);
        }
        if let Some(server) = &self.server {
            // (none comes in the meantime: the listener refuses them until
            // it has the new pool)
            if let Some(snapshot) = server.shared.latest.lock().as_mut() {
                staging::restage(&mut snapshot.images, pool.as_deref(), &mut done);
            }
            server.shared.staging.lock().gpu_reset(pool);
        }
    }

    /// Gives up the staged copies of the snapshot's images that are on the
    /// GPU (`on_gpu`): a staged region kept alive pins its staging chunk, and
    /// held every upload of the viewer back by up to 9 frames
    /// (`StagingPool::prepare`). The pixels stay, to stage them again.
    pub fn release_staged(&mut self, on_gpu: impl Fn(&Uuid) -> bool) {
        for image in self.snapshot.iter_mut().flat_map(|snapshot| &mut snapshot.images) {
            if on_gpu(&image.id) {
                image.staged = None;
            }
        }
    }

    /// The snapshot's images that are neither on the GPU nor staged, and
    /// whose pixels must be staged again before it can be shown.
    fn unstaged(&self, on_gpu: impl Fn(&Uuid) -> bool) -> Vec<protocol::PreparedImage> {
        self.snapshot
            .iter()
            .flat_map(|snapshot| &snapshot.images)
            .filter(|image| image.staged.is_none() && !on_gpu(&image.id))
            .cloned()
            .collect()
    }

    /// Stages again, on a job, the images of the snapshot that are neither
    /// on the GPU nor staged, and hands them to the snapshot when done. Not
    /// expected: the GPU keeps a snapshot's images while it has them, and the
    /// listener stages those new to it. A safety net, so that the preview
    /// never waits for one forever.
    pub fn restage_missing(
        &mut self,
        pool: Arc<aurora_render::StagingPool>,
        jobs: &crate::scene::jobs::Jobs,
        on_gpu: impl Fn(&Uuid) -> bool,
    ) {
        if let Some(done) = self.restaging.as_ref().and_then(|restaging| restaging.done(&pool)) {
            self.restaging = None;
            let mut given = false;
            for image in self.snapshot.iter_mut().flat_map(|snapshot| &mut snapshot.images) {
                if image.staged.is_none()
                    && let Some(staged) = done.get(&image.id)
                {
                    image.staged = Some(staged.clone());
                    given = true;
                }
            }
            if given {
                self.revision = None;
                return;
            }
        }
        if self.restaging.is_some() {
            return;
        }
        let images = self.unstaged(on_gpu);
        if !images.is_empty() {
            log::warn!(
                "Blender live: {} image(s) neither on the GPU nor staged; staged again",
                images.len()
            );
            self.restaging = Some(staging::Restaging::start(images, pool, jobs));
        }
    }

    pub fn visible_snapshot(&self) -> Option<protocol::Prepared> {
        let mut snapshot = self.snapshot.clone()?;
        snapshot.sources.retain(|s| self.state(s.id) == SourceState::Visible);
        snapshot.meshes.retain(|m| {
            self.state(m.source) == SourceState::Visible
                && self.state(self.linked_root(m.source)) == SourceState::Visible
                && (m.skin.is_some()
                    || self
                        .placements
                        .get(&self.linked_root(m.source))
                        .is_none_or(|p| p.location != objects::Location::Detached))
        });
        snapshot.triangles = snapshot
            .sources
            .iter()
            .filter(|s| snapshot.meshes.iter().any(|m| m.source == s.id))
            .flat_map(|s| &s.scene.models)
            .map(|m| m.triangles())
            .sum();
        let textures: HashSet<_> = snapshot
            .meshes
            .iter()
            .flat_map(|m| &m.materials)
            .flatten()
            .flat_map(|(_, m)| {
                [
                    m.base_color_texture,
                    m.normal_texture,
                    m.metallic_roughness_texture,
                    m.emissive_texture,
                ]
                .into_iter()
                .flatten()
            })
            .collect();
        snapshot.images.retain(|image| textures.contains(&image.id));
        Some(snapshot)
    }

    pub fn running(&self) -> bool {
        self.server.is_some()
    }

    pub fn start(
        &mut self,
        supported: HashSet<String>,
        rest_axes: std::collections::HashMap<String, [f32; 16]>,
        ctx: &egui::Context,
        pool: Arc<aurora_render::StagingPool>,
    ) {
        if self.running() {
            return;
        }
        // The secret is written before the port opens, so the add-on never
        // meets a listening preview with a stale file.
        let token = token::folder()
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))
            .and_then(|folder| token::File::write(&folder, self.port));
        let started = token.and_then(|token| {
            let (shared, thread) = transport::start(self.port, token.secret().to_owned(), supported, rest_axes, ctx.clone(), Some(pool))?;
            Ok(Server {
                shared,
                thread: Some(thread),
                _token: Some(token),
            })
        });
        match started {
            Ok(server) => {
                self.server = Some(server);
                self.error = None;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    pub fn stop(&mut self) {
        self.import = Default::default();
        self.received_at = None;
        self.changed.clear();
        self.thumbnails.clear();
        self.quick_look = None;
        // a search names objects of this preview: the next one starts clear
        self.view.query.clear();
        self.undo = None;
        self.undo_requested = false;
        self.start_requested = false;
        self.stop_server();
        self.clear = true;
    }

    /// Tells the listener thread to stop, and keeps it until it has.
    fn stop_server(&mut self) {
        self.closing.retain(|thread| !thread.is_finished());
        if let Some(mut server) = self.server.take() {
            self.closing.extend(server.thread.take());
        }
    }

    /// The session ended: stopped and empty again, ready for the next login.
    /// The listener thread told to stop is still waited for at exit: a quit
    /// on the grid comes through here first (the region's LogoutReply).
    pub fn reset(&mut self) {
        self.stop_server();
        *self = Live {
            closing: std::mem::take(&mut self.closing),
            ..Default::default()
        };
    }

    /// The viewer quits, its renderer not dropped yet: stops the preview and
    /// waits up to `timeout` for its listener thread, false if it still runs.
    ///
    /// The thread shares the staging pool, whose buffers keep the GPU device.
    /// Told to stop and not waited for, it dropped the pool while the main
    /// thread was in `exit`: last owner of the device, it destroyed the
    /// buffers and the device under the finalizers of NVIDIA's driver on
    /// Linux, a crash there (SIGSEGV or a corrupted heap, in
    /// `vkDestroyBuffer` or `vkDestroyDevice`). With the thread gone first,
    /// what it shared is freed by the main thread.
    pub fn close_for_exit(&mut self, timeout: std::time::Duration) -> bool {
        self.stop_server();
        let deadline = std::time::Instant::now() + timeout;
        while let Some(thread) = self.closing.pop() {
            while !thread.is_finished() {
                if std::time::Instant::now() >= deadline {
                    self.closing.push(thread);
                    return false;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            // (a panic in it is logged by the panic hook)
            let _ = thread.join();
        }
        true
    }

    /// Builds the thumbnails of the objects that changed, on the job pool;
    /// only while the window is open (closed, nothing is drawn).
    pub fn update_thumbnails(
        &mut self,
        jobs: &crate::scene::jobs::Jobs,
        lib: &std::sync::Arc<crate::scene::avatar::AvatarLibrary>,
        ctx: &egui::Context,
    ) {
        if !self.open {
            return;
        }
        self.thumbnails.set_rig(lib);
        // Quick look bends its rigged parts as the Avatar tab bends ours
        let key = (self.bend.elbows.to_bits(), self.bend.knees.to_bits());
        if self.quick_pose.0 != key {
            self.quick_pose = (key, thumbnail::bent_pose(&lib.rig, self.bend.elbows, self.bend.knees));
        }
        let Some(snapshot) = &self.snapshot else {
            self.thumbnails.clear();
            return;
        };
        let groups = thumbnail::Group::of(&snapshot.sources, &self.changed, |id| self.state(id) != SourceState::Removed);
        let wait = self.thumbnails.update(&groups, &snapshot.images, std::time::Instant::now(), |job| {
            let ctx = ctx.clone();
            jobs.execute(move || {
                job();
                ctx.request_repaint();
            });
        });
        if let Some(wait) = wait {
            ctx.request_repaint_after(wait);
        }
    }

    /// Demo: a plug-in connected, naming its program and version (`None`:
    /// an older plug-in, which does not), as the features control does.
    pub fn demo_connect(&mut self, program: Option<(&str, &str)>) {
        let Some(server) = &self.server else { return };
        let mut status = server.shared.status.lock();
        status.connected = true;
        status.program = program.and_then(|(app, version)| Program::parse(&serde_json::json!({ "app": app, "version": version })));
    }

    /// Opens `source`'s row in place, on its Quick look (the demo's
    /// `quick-look` and `place` tabs).
    pub fn open_quick_look(&mut self, source: Uuid) {
        self.quick_look = Some(source);
    }

    pub fn take_latest(&mut self) -> Option<protocol::Prepared> {
        self.server.as_ref()?.shared.latest.lock().take()
    }

    pub fn show(&mut self, ctx: &egui::Context, p: &crate::theme::Palette, can_upload: bool) -> bool {
        self.addon.poll();
        self.maya_addon.poll();
        self.installer.poll();
        ui::show(self, ctx, p, can_upload)
    }
}
