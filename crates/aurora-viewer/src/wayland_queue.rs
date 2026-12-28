//! An event queue of the viewer's own on winit's Wayland connection, for
//! what winit does not ask the compositor for the viewer: a window outside
//! brought in front (outside/activation.rs), the frame callbacks that
//! tell whether the main window is drawn (window_hidden.rs), and those a
//! Fifo present waits for (present_gate.rs).
//!
//! winit reads the connection; a queue only hands its objects what was
//! read for them, once a frame (`Queue::pump`). The present gate, on the
//! render thread or that of sl-ngx's presenter, reads it itself, a bounded
//! time (`Queue::read_for`): winit's thread may be waiting for the render
//! thread meanwhile. The surfaces
//! are winit's: they are named by their address, and read as objects only
//! from a window that is open. The object is used before the caller
//! returns, but for the present gate, which keeps it for its window's
//! renderer: the renderer keeps that window open (`Queue::object`).

use std::ffi::c_void;
use std::os::fd::AsRawFd;
use std::ptr::NonNull;
use std::time::Duration;

use wayland_client::backend::{Backend, ObjectId, WaylandError};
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

    /// Hands our objects the events read for them, without sending.
    pub fn dispatch_pending(&mut self, state: &mut S) -> Result<usize, DispatchError> {
        self.queue.dispatch_pending(state)
    }

    /// Sends what our objects asked, and waits for the compositor to
    /// answer all of it (the registry's globals).
    pub fn roundtrip(&mut self, state: &mut S) -> Result<usize, DispatchError> {
        self.queue.roundtrip(state)
    }

    /// Sends what our objects asked, then reads the connection, waiting at
    /// most `timeout` for something to read; events already read for this
    /// queue return at once ([`dispatch_pending`](Self::dispatch_pending)
    /// hands them on). libwayland's reads from several threads: each prepared
    /// reader waits for the others to read or give up, and winit's thread
    /// reads the same socket as soon as it is readable; a read given up
    /// drops its guard, which cancels it.
    pub fn read_for(&self, timeout: Duration) -> Result<(), WaylandError> {
        self.flush();
        let Some(guard) = self.queue.prepare_read() else {
            return Ok(());
        };
        let mut poll = libc::pollfd {
            fd: guard.connection_fd().as_raw_fd(),
            events: libc::POLLIN | libc::POLLERR,
            revents: 0,
        };
        let ms = libc::c_int::try_from(timeout.as_millis()).unwrap_or(libc::c_int::MAX).max(1);
        // SAFETY: one `pollfd`, alive for the call, on the connection's
        // socket, which the guard keeps open.
        let ready = unsafe { libc::poll(&raw mut poll, 1, ms) };
        // (timed out, or interrupted: the caller asks again)
        if ready <= 0 {
            return Ok(());
        }
        match guard.read() {
            Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(()),
            read => read.map(drop),
        }
    }

    pub fn flush(&self) {
        // (a full socket keeps them for the next flush)
        if let Err(e) = self.connection.flush() {
            log::debug!("wayland: our requests were not sent ({e})");
        }
    }

    /// `surface` as an object of this connection, to be used while its
    /// window is open: before the caller returns, or, by the present gate
    /// (present_gate.rs), in the presents of the window's renderer.
    pub fn object(&self, surface: NonNull<c_void>) -> Option<wl_surface::WlSurface> {
        // SAFETY: the surface of a window of winit's that is open (the
        // callers take it from the window): a live `wl_surface` of the
        // display this connection is on. All but one use it before they
        // return. The present gate keeps it and asks its frame callbacks
        // of it from the renderer's presents alone: the renderer keeps the
        // window open until it is dropped (the host's `Arc`, or
        // `render_thread::KeepAlive` for a render thread left behind), so
        // the surface outlives the last use. What the gate still holds
        // after that (`WindowGate::close`, at the exit) is let go without
        // a request to the surface.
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
