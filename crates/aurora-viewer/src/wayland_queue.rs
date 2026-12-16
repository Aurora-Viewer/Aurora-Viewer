//! An event queue of the viewer's own on winit's Wayland connection, for
//! what winit does not ask the compositor for the viewer: a window outside
//! brought in front (outside/activation.rs), and the frame callbacks that
//! tell whether the main window is drawn (window_hidden.rs).
//!
//! winit reads the connection; a queue only hands its objects what was
//! read for them, once a frame (`Queue::pump`). The surfaces are winit's:
//! they are named by their address, and read as objects only from a window
//! that is open when they are used.

use std::ffi::c_void;
use std::ptr::NonNull;

use wayland_client::backend::{Backend, ObjectId};
use wayland_client::protocol::wl_surface;
use wayland_client::{Connection, DispatchError, EventQueue, Proxy, QueueHandle};
use winit::event_loop::ActiveEventLoop;
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use winit::window::Window;

pub(crate) struct Queue<S> {
    connection: Connection,
    queue: EventQueue<S>,
}

impl<S> Queue<S> {
    /// A queue on winit's connection, on a Wayland session; `None` on any
    /// other. Every queue is dropped before winit's event loop ends, from
    /// `App::exiting`.
    pub fn new(event_loop: &ActiveEventLoop) -> Option<Self> {
        let RawDisplayHandle::Wayland(handle) = event_loop.display_handle().ok()?.as_raw() else {
            return None;
        };
        // SAFETY: the `wl_display` of winit's event loop, which lives
        // until that loop ends; every queue is dropped before, from
        // `App::exiting` (the windows outside's in `Outside::exit`).
        let backend = unsafe { Backend::from_foreign_display(handle.display.as_ptr().cast()) };
        let connection = Connection::from_backend(backend);
        let queue = connection.new_event_queue();
        Some(Self { connection, queue })
    }

    pub fn connection(&self) -> &Connection {
        &self.connection
    }

    pub fn handle(&self) -> QueueHandle<S> {
        self.queue.handle()
    }

    /// Hands our objects the events winit read for them, then sends what
    /// they asked.
    pub fn pump(&mut self, state: &mut S) -> Result<usize, DispatchError> {
        let dispatched = self.queue.dispatch_pending(state);
        self.flush();
        dispatched
    }

    pub fn flush(&self) {
        // (a full socket keeps them for the next flush)
        if let Err(e) = self.connection.flush() {
            log::debug!("wayland: our requests were not sent ({e})");
        }
    }

    /// `surface` as an object of this connection: used before the caller
    /// returns, while its window is open, and never kept.
    pub fn object(&self, surface: NonNull<c_void>) -> Option<wl_surface::WlSurface> {
        // SAFETY: the surface of a window of winit's that is open (the
        // callers take it from the window): a live `wl_surface` of the
        // display this connection is on, used before they return.
        let id = unsafe { ObjectId::from_ptr(wl_surface::WlSurface::interface(), surface.as_ptr().cast()) }.ok()?;
        wl_surface::WlSurface::from_id(&self.connection, id).ok()
    }
}

/// The `wl_surface` of a window of winit's, on a Wayland session.
pub(crate) fn surface(window: &Window) -> Option<NonNull<c_void>> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Wayland(handle) => Some(handle.surface),
        _ => None,
    }
}
