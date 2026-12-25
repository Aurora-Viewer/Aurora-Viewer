//! The Wayland side of the renderer's present gate (aurora-render
//! `present_gate.rs`): where the compositor has no `wp_fifo_manager_v1`,
//! Mesa paces a Fifo window with frame callbacks and waits for each with no
//! time limit, and a compositor sends none to a window it does not draw
//! (#6975). This side asks for a frame callback of its own before each of
//! the window's presents, on a queue of the viewer's on winit's connection
//! (wayland_queue.rs), and tells the render thread whether it came, waiting
//! a bounded time for it.
//!
//! A compositor with `wp_fifo_manager_v1` (Hyprland, recent KWin and
//! Mutter) gets no gate: Mesa uses that protocol there, which a hidden
//! window does not block.
//!
//! The render thread, or the thread of sl-ngx's presenter while DLSS frame
//! generation presents, reads it under a lock, which [`WindowGate::close`]
//! takes the queue from: before winit's event loop ends (`App::exiting`),
//! and when the renderer is replaced.

use aurora_render::Renderer;
use winit::event_loop::ActiveEventLoop;
use winit::window::Window;

/// The gate given to the window's renderer, for closing it.
#[derive(Default)]
pub(crate) struct WindowGate {
    #[cfg(target_os = "linux")]
    open: Option<imp::Closer>,
}

impl WindowGate {
    /// For the window's new renderer: on a Wayland compositor without
    /// `wp_fifo_manager_v1`, its side of the gate. The one of a renderer it
    /// replaces is closed.
    #[cfg_attr(not(target_os = "linux"), allow(unused_variables))]
    pub fn open(&mut self, event_loop: &ActiveEventLoop, window: &Window, renderer: &mut Renderer) {
        self.close();
        #[cfg(target_os = "linux")]
        if let Some((side, closer)) = imp::open(event_loop, window) {
            renderer.set_present_gate(Box::new(side));
            self.open = Some(closer);
        }
    }

    /// The queue on winit's connection let go: before the event loop ends,
    /// and before the renderer that has the gate is replaced. Its presents
    /// then wait for nothing it could answer, and are skipped while an image
    /// is kept.
    pub fn close(&mut self) {
        #[cfg(target_os = "linux")]
        if let Some(closer) = self.open.take() {
            closer.close();
        }
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::{Duration, Instant};

    use wayland_client::protocol::{wl_callback, wl_registry, wl_surface};
    use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
    use winit::event_loop::ActiveEventLoop;
    use winit::window::Window;

    use crate::wayland_queue::{Queue, surface};

    /// The protocol through which Mesa paces a Fifo window without frame
    /// callbacks (`wsi_common_wayland.c`, `chain->fifo`).
    const FIFO_MANAGER: &str = "wp_fifo_manager_v1";

    /// What the compositor told our objects.
    #[derive(Default)]
    struct Answers {
        /// It offers [`FIFO_MANAGER`].
        fifo: bool,
        /// The number of the last callback it answered.
        done: u64,
    }

    struct Inner {
        queue: Queue<Answers>,
        answers: Answers,
        /// The window's surface: its renderer, which has this gate, keeps
        /// the window open (the host's `Arc`, or `render_thread::KeepAlive`).
        surface: wl_surface::WlSurface,
        /// The callback asked, and its number.
        asked: Option<(u64, wl_callback::WlCallback)>,
        /// The number of the last callback asked.
        asks: u64,
    }

    type Shared = Arc<Mutex<Option<Inner>>>;

    /// The main thread's handle on the gate.
    pub(super) struct Closer(Shared);

    impl Closer {
        pub(super) fn close(self) {
            // (dropped here, on winit's thread: `Inner`'s drop)
            let inner = self.0.lock().unwrap_or_else(PoisonError::into_inner).take();
            drop(inner);
        }
    }

    /// The render thread's side.
    pub(super) struct Side(Shared);

    /// The gate of `window`, where the compositor has no
    /// [`FIFO_MANAGER`]; `None` off Wayland, or with one.
    pub(super) fn open(event_loop: &ActiveEventLoop, window: &Window) -> Option<(Side, Closer)> {
        let mut queue = Queue::<Answers>::new(event_loop)?;
        let registry = queue.connection().display().get_registry(&queue.handle(), ());
        let mut answers = Answers::default();
        let read = queue.roundtrip(&mut answers);
        // (the registry has no destructor request: it leaves the queue on
        // our side)
        if let Err(e) = queue.connection().backend().destroy_object(&registry.id()) {
            log::debug!("presentation: the registry left not destroyed ({e})");
        }
        if let Err(e) = read {
            log::warn!("presentation: the compositor's globals could not be read ({e}): no present gate");
            return None;
        }
        if answers.fifo {
            log::info!("presentation: the compositor has {FIFO_MANAGER}, which paces a hidden window: no present gate");
            return None;
        }
        let surface = surface(window).and_then(|s| queue.object(s))?;
        log::info!(
            "presentation: the compositor has no {FIFO_MANAGER}: a Fifo present waits for its frame callbacks a bounded time, not the driver's unbounded wait"
        );
        let shared = Arc::new(Mutex::new(Some(Inner {
            queue,
            answers,
            surface,
            asked: None,
            asks: 0,
        })));
        Some((Side(Arc::clone(&shared)), Closer(shared)))
    }

    impl Side {
        fn with<T>(&self, closed: T, f: impl FnOnce(&mut Inner) -> T) -> T {
            match self.0.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
                Some(inner) => f(inner),
                None => closed,
            }
        }
    }

    impl aurora_render::present_gate::PresentGate for Side {
        fn tag(&mut self) {
            self.with((), Inner::tag);
        }

        fn shown(&mut self, wait: Duration) -> bool {
            // (closed: the viewer is closing, or the renderer replaced)
            self.with(false, |inner| inner.shown(wait))
        }

        fn forget(&mut self) {
            self.with((), Inner::forget);
        }
    }

    impl Inner {
        /// A frame callback asked of the surface: pending state, it leaves
        /// with the present's commit, the driver's own callback with it.
        fn tag(&mut self) {
            self.forget();
            self.asks += 1;
            let callback = self.surface.frame(&self.queue.handle(), self.asks);
            // (a surface gone: nothing will answer, the presents go as
            // before)
            if callback.is_alive() {
                self.asked = Some((self.asks, callback));
            }
            self.queue.flush();
        }

        /// Whether the callback asked was answered, reading the connection
        /// for at most `wait`. True with none asked, or a connection that
        /// failed: the driver's own wait then returns at once (Mesa gives
        /// up a present on a failed connection).
        fn shown(&mut self, wait: Duration) -> bool {
            let Some((asked, _)) = self.asked else {
                return true;
            };
            let deadline = Instant::now() + wait;
            loop {
                if let Err(e) = self.queue.dispatch_pending(&mut self.answers) {
                    log::debug!("presentation: the compositor's events not read ({e})");
                    return true;
                }
                if self.answers.done >= asked {
                    return true;
                }
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return false;
                }
                if let Err(e) = self.queue.read_for(left) {
                    log::debug!("presentation: the connection not read ({e})");
                    return true;
                }
            }
        }

        /// The callback asked is left: its `done` may still come, which
        /// wayland-backend drops for an object whose data `destroy_object`
        /// cleared (window_hidden.rs `forget`), and an older number never
        /// answers a newer callback. (An answered one is gone already:
        /// `done` is its destructor.)
        fn forget(&mut self) {
            if let Some((_, callback)) = self.asked.take()
                && callback.is_alive()
                && let Err(e) = self.queue.connection().backend().destroy_object(&callback.id())
            {
                log::debug!("presentation: the frame callback left not destroyed ({e})");
            }
        }
    }

    impl Drop for Inner {
        fn drop(&mut self) {
            self.forget();
            self.queue.flush();
        }
    }

    impl Dispatch<wl_registry::WlRegistry, ()> for Answers {
        fn event(
            answers: &mut Self,
            _: &wl_registry::WlRegistry,
            event: wl_registry::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let wl_registry::Event::Global { interface, .. } = event
                && interface == FIFO_MANAGER
            {
                answers.fifo = true;
            }
        }
    }

    impl Dispatch<wl_callback::WlCallback, u64> for Answers {
        fn event(
            answers: &mut Self,
            _: &wl_callback::WlCallback,
            event: wl_callback::Event,
            asked: &u64,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let wl_callback::Event::Done { .. } = event {
                answers.done = answers.done.max(*asked);
            }
        }
    }
}
