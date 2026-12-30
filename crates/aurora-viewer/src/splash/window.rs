//! The splash process: a small borderless window drawn on the CPU
//! (`card.rs`, into a `softbuffer` surface), so that it needs nothing of
//! the GPU the viewer is still preparing. It reads the viewer's lines on
//! its standard input (`progress::Message`) and closes on `done` or when
//! the viewer is gone.

use super::card::{self, Card, SIZE};
use super::progress::Message;
use std::io::{BufRead, Write};
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy, OwnedDisplayHandle},
    window::{Window, WindowId},
};

/// What the reader thread and AccessKit hand the window.
#[derive(Debug)]
enum Input {
    Message(Message),
    /// The viewer closed our input: it is gone, or done with us.
    Closed,
    AccessKit(accesskit_winit::Event),
}

impl From<accesskit_winit::Event> for Input {
    fn from(event: accesskit_winit::Event) -> Self {
        Self::AccessKit(event)
    }
}

pub fn run() -> anyhow::Result<()> {
    let event_loop = EventLoop::<Input>::with_user_event().build()?;
    let proxy = event_loop.create_proxy();
    spawn_reader(proxy.clone())?;
    let mut app = Splash {
        card: Card::new(),
        surface: None,
        window: None,
        input: None,
        proxy,
        opened: Instant::now(),
        hold: card::hold(),
        closing: false,
        shown: false,
        next_repaint: Some(Instant::now()),
        error: None,
    };
    event_loop.run_app(&mut app)?;
    if let Some(error) = app.error {
        anyhow::bail!(error);
    }
    Ok(())
}

/// Reads the viewer's lines; its end (the viewer gone) closes the splash.
fn spawn_reader(proxy: EventLoopProxy<Input>) -> std::io::Result<()> {
    std::thread::Builder::new().name("aurora-splash-input".into()).spawn(move || {
        let stdin = std::io::stdin();
        for line in stdin.lock().lines() {
            let Ok(line) = line else { break };
            if let Some(message) = Message::parse(&line)
                && proxy.send_event(Input::Message(message)).is_err()
            {
                return;
            }
        }
        let _ = proxy.send_event(Input::Closed);
    })?;
    Ok(())
}

struct Splash {
    card: Card,
    surface: Option<softbuffer::Surface<OwnedDisplayHandle, Arc<Window>>>,
    window: Option<Arc<Window>>,
    input: Option<egui_winit::State>,
    proxy: EventLoopProxy<Input>,
    opened: Instant,
    hold: Option<Duration>,
    closing: bool,
    shown: bool,
    next_repaint: Option<Instant>,
    error: Option<String>,
}

impl Splash {
    /// Closes now, or once `AURORA_DEMO_SPLASH_HOLD` has passed (a held
    /// splash shows first, for its capture).
    fn close(&mut self, event_loop: &ActiveEventLoop) {
        self.closing = true;
        if self.hold.is_none() {
            self.card.capture();
            event_loop.exit();
        }
    }

    fn render(&mut self, event_loop: &ActiveEventLoop) -> anyhow::Result<()> {
        let window = self.window.clone().ok_or_else(|| anyhow::anyhow!("no splash window"))?;
        let size = window.inner_size();
        let (Some(width), Some(height)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return Ok(());
        };
        let raw = self
            .input
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("no splash input"))?
            .take_egui_input(&window);
        let (delay, platform_output) = self.card.draw(raw, [size.width as usize, size.height as usize]);
        // as the crash window: AccessKit's tree lives in platform_output
        self.input
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("no splash input"))?
            .handle_platform_output_with_event_loop(&window, event_loop, platform_output);
        let surface = self.surface.as_mut().ok_or_else(|| anyhow::anyhow!("no splash surface"))?;
        surface.resize(width, height).map_err(|e| anyhow::anyhow!("{e}"))?;
        let mut buffer = surface.buffer_mut().map_err(|e| anyhow::anyhow!("{e}"))?;
        if buffer.len() == self.card.pixels().len() {
            buffer.copy_from_slice(self.card.pixels());
        }
        buffer.present().map_err(|e| anyhow::anyhow!("{e}"))?;
        if !self.shown {
            // shown once its first image is in it: no white flash
            self.shown = true;
            if crate::window_show::leaves_front() {
                crate::window_show::show_behind(&window);
            } else {
                window.set_visible(true);
                // the viewer's own window takes the focus back when it shows
                #[cfg(windows)]
                // SAFETY: no pointer; a refusal only leaves the focus where it is.
                unsafe {
                    windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(
                        windows_sys::Win32::UI::WindowsAndMessaging::ASFW_ANY,
                    );
                }
            }
            // the viewer logs when the splash was on screen; nobody reads it
            // when started by hand
            let mut out = std::io::stdout();
            let _ = writeln!(out, "shown").and_then(|()| out.flush());
        }
        if delay < Duration::from_secs(1) {
            self.next_repaint = Some(Instant::now() + delay.max(Duration::from_millis(16)));
        }
        Ok(())
    }
}

/// Centred on the screen the viewer will most likely open on.
fn centred(event_loop: &ActiveEventLoop) -> Option<winit::dpi::PhysicalPosition<i32>> {
    let monitor = event_loop.primary_monitor().or_else(|| event_loop.available_monitors().next())?;
    let (pos, size, scale) = (monitor.position(), crate::screen_info::size(&monitor)?, monitor.scale_factor());
    let (w, h) = ((SIZE.x as f64 * scale) as i32, (SIZE.y as f64 * scale) as i32);
    Some(winit::dpi::PhysicalPosition::new(
        pos.x + (size.width as i32 - w) / 2,
        pos.y + (size.height as i32 - h) / 2,
    ))
}

impl ApplicationHandler<Input> for Splash {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let setup = || -> anyhow::Result<_> {
            let mut attrs = crate::cli::with_desktop_id(Window::default_attributes())
                .with_title(crate::cli::window_title())
                .with_decorations(false)
                .with_resizable(false)
                .with_visible(false)
                // (a test's splash leaves the front to the user like it)
                .with_active(!crate::window_show::leaves_front())
                .with_inner_size(winit::dpi::LogicalSize::new(SIZE.x, SIZE.y));
            if let Some(at) = centred(event_loop) {
                attrs = attrs.with_position(at);
            }
            #[cfg(windows)]
            {
                use winit::platform::windows::{CornerPreference, WindowAttributesExtWindows};
                // almost square corners and the shadow of a window
                attrs = attrs
                    .with_corner_preference(CornerPreference::RoundSmall)
                    .with_undecorated_shadow(true);
            }
            let window = Arc::new(event_loop.create_window(attrs)?);
            let display = softbuffer::Context::new(event_loop.owned_display_handle()).map_err(|e| anyhow::anyhow!("{e}"))?;
            let surface = softbuffer::Surface::new(&display, window.clone()).map_err(|e| anyhow::anyhow!("{e}"))?;
            let mut input = egui_winit::State::new(
                self.card.context().clone(),
                egui::ViewportId::ROOT,
                &window,
                Some(window.scale_factor() as f32),
                None,
                None,
            );
            // still hidden here: AccessKit's adapter panics on a visible window
            input.init_accesskit(event_loop, &window, self.proxy.clone());
            Ok((window, surface, input))
        };
        match setup() {
            Ok((window, surface, input)) => {
                self.next_repaint = Some(Instant::now());
                self.window = Some(window);
                self.surface = Some(surface);
                self.input = Some(input);
            }
            Err(error) => {
                self.error = Some(error.to_string());
                event_loop.exit();
            }
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, input: Input) {
        match input {
            Input::Message(Message::Step(step)) => {
                if self.card.set_step(step) {
                    self.next_repaint = Some(Instant::now());
                }
            }
            Input::Message(Message::Version(version)) => {
                if self.card.set_version(version) {
                    self.next_repaint = Some(Instant::now());
                }
            }
            Input::Message(Message::Done) | Input::Closed => self.close(event_loop),
            Input::AccessKit(event) => {
                let Some(window) = self.window.as_ref() else {
                    return;
                };
                let Some(window_event) = crate::accesskit_events::for_window(event, window.id()) else {
                    return;
                };
                let route = crate::accesskit_events::route(window_event);
                let ctx = self.card.context().clone();
                let Some(input) = self.input.as_mut() else {
                    return;
                };
                if crate::accesskit_events::apply(route, &ctx, input) {
                    self.next_repaint = Some(Instant::now());
                }
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            // nothing to cancel: the viewer goes on starting behind it
            WindowEvent::CloseRequested => {}
            WindowEvent::RedrawRequested => {
                if let Err(error) = self.render(event_loop) {
                    self.error = Some(error.to_string());
                    event_loop.exit();
                }
            }
            event => {
                if let (Some(input), Some(window)) = (&mut self.input, &self.window) {
                    let _ = input.on_window_event(window, &event);
                }
            }
        }
    }

    /// As the viewer's own window and the crash window do: egui-winit's
    /// state and the window go while the event loop, and with it the
    /// Wayland connection, still lives. Dropped after `run_app`, the
    /// clipboard's worker destroyed its objects on a closed connection and
    /// the splash process ended in a segmentation fault on Wayland as it
    /// closed (#3776).
    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.input = None;
        self.surface = None;
        self.window = None;
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // asked to close and held long enough (`AURORA_DEMO_SPLASH_HOLD`)
        let leave = self.closing.then(|| self.opened + self.hold.unwrap_or_default());
        if leave.is_some_and(|t| Instant::now() >= t) && self.shown {
            self.card.capture();
            event_loop.exit();
            return;
        }
        // drawn from here, not on a redraw request: Windows sends none to
        // a window still hidden, and it shows once drawn
        if self.next_repaint.is_some_and(|t| Instant::now() >= t) {
            self.next_repaint = None;
            if let Err(error) = self.render(event_loop) {
                self.error = Some(error.to_string());
                event_loop.exit();
                return;
            }
        }
        let wake = match (self.next_repaint, leave) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        event_loop.set_control_flow(wake.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }
}
