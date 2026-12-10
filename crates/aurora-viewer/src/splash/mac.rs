//! The startup splash on macOS: a small window of the viewer itself, where
//! the other systems show one of another process, which here would add a
//! second icon to the Dock.
//!
//! The renderer's start holds the main thread, tens of seconds on the first
//! start after an install or an update, and AppKit's windows live on that
//! thread alone. So the main thread only opens the window ([`ready`]) and
//! closes it ([`hide`]); what it shows is a Core Animation layer that
//! belongs to no view, which another thread may change, and a thread of the
//! splash draws the card into it (`card.rs`, the other systems' own) as the
//! start goes on.
//!
//! A window ordered in from the event that starts the viewer reaches the
//! screen at the next turn of the main run loop only, whatever is flushed
//! or displayed before (measured on macOS 27.2), and the renderer's start
//! lets none come: ordered in there, the splash was seen once the start was
//! over. So it opens before the viewer's window is made, and the start
//! goes on at a later turn, once AppKit counts the splash as seen
//! ([`ready`]; a run loop run inside one of winit's events brings it
//! events it refuses there).

use super::card::{self, Card, SIZE};
use crate::window_show::native;
use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchTime};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, Message};
use objc2_app_kit::{
    NSAnimatablePropertyContainer, NSAnimationContext, NSBackingStoreType, NSColor, NSScreen, NSWindow, NSWindowAnimationBehavior,
    NSWindowOcclusionState, NSWindowOrderingMode, NSWindowStyleMask,
};
use objc2_core_foundation::{CFData, CFRetained, CGFloat, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapInfo, CGColor, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage, CGImageAlphaInfo, CGImageByteOrderInfo,
    kCGColorSpaceSRGB,
};
use objc2_foundation::NSString;
use objc2_quartz_core::{CALayer, CATransaction};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, Once};
use std::time::{Duration, Instant};
use winit::monitor::MonitorHandle;
use winit::platform::macos::MonitorHandleExtMacOS;

/// The fade onto the viewer's window, in seconds.
const FADE: f64 = 0.25;
/// The longest the start waits for the card's first picture, which is
/// drawn while the viewer reads its settings: the splash then opens plain.
const FIRST_PICTURE: Duration = Duration::from_millis(300);
/// The longest the start waits for the splash to be seen: it never is
/// where the screen is locked or asleep, or under another window.
const ON_SCREEN: Duration = Duration::from_millis(250);

/// Where the card is drawn.
struct Canvas {
    layer: Retained<CALayer>,
    /// Pixels a point.
    scale: CGFloat,
    /// Told of each picture: the splash opens with the first.
    drawn: Sender<()>,
}

// SAFETY: Core Animation's layers are safe to change from any thread inside
// a transaction, as long as no view owns them: this one is laid on a view's
// layer, and once handed over only the splash's thread changes it.
unsafe impl Send for Canvas {}

/// The splash's window, and the viewer's once it is made.
struct Open {
    panel: Retained<NSWindow>,
    viewer: Option<Retained<NSWindow>>,
    since: Instant,
    seen: bool,
}

/// To the splash's thread; None where the launch shows no splash.
static CANVAS: Mutex<Option<Sender<Canvas>>> = Mutex::new(None);
static GONE: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// On the main thread.
    static OPEN: RefCell<Option<Open>> = const { RefCell::new(None) };
}

/// The splash's thread, which has the card ready by the time there is a
/// window to show it in.
pub fn start() {
    let (canvas, canvases) = mpsc::channel();
    match std::thread::Builder::new()
        .name("aurora-splash".into())
        .spawn(move || draw(&canvases))
    {
        Ok(_) => *CANVAS.lock().unwrap_or_else(|e| e.into_inner()) = Some(canvas),
        Err(e) => eprintln!("startup splash: no thread ({e})"),
    }
}

/// Opens the splash at its first call, in the middle of the screen the
/// viewer's window is to open on, and tells whether the start may go on:
/// at once where the launch shows no splash, at a later turn of the main
/// run loop where it does, once the splash is seen. On the main thread.
pub fn ready(monitor: Option<&MonitorHandle>) -> bool {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| order_in(monitor));
    OPEN.with_borrow_mut(|open| {
        let Some(open) = open else {
            return true;
        };
        if !open.seen && seen(&open.panel) {
            open.seen = true;
            super::on_screen();
        }
        open.seen || open.since.elapsed() >= ON_SCREEN
    })
}

fn order_in(monitor: Option<&MonitorHandle>) {
    let Some(thread) = CANVAS.lock().unwrap_or_else(|e| e.into_inner()).take() else {
        return;
    };
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let screen = monitor.and_then(MonitorHandleExtMacOS::ns_screen).map(|screen| {
        // SAFETY: winit's pointer is to one of AppKit's screens, which
        // AppKit keeps for as long as its list of screens stands: no
        // shorter than this call, on the main thread.
        unsafe { &*screen.cast::<NSScreen>() }.retain()
    });
    let Some((panel, layer, scale)) = open(mtm, screen) else {
        log::warn!("startup splash: no screen, the start shows none");
        return;
    };
    let (drawn, pictures) = mpsc::channel();
    if thread.send(Canvas { layer, scale, drawn }).is_err() || pictures.recv_timeout(FIRST_PICTURE).is_err() {
        log::warn!("startup splash: it opens before its first picture");
    }
    panel.orderFront(None);
    OPEN.set(Some(Open {
        panel,
        viewer: None,
        since: Instant::now(),
        seen: false,
    }));
}

/// The viewer's window, made in front of the splash and not seen yet: the
/// splash fades over it.
pub fn over(window: &winit::window::Window) {
    OPEN.with_borrow_mut(|open| {
        if let Some(open) = open {
            open.viewer = native(window);
        }
    });
}

/// The viewer shows its first frame (`faded`: the splash fades onto it), or
/// the start failed. On the main thread.
pub fn hide(faded: bool) {
    let Some(since) = OPEN.with_borrow(|open| {
        let open = open.as_ref()?;
        // over the viewer's window, which came in front of it
        if let (true, Some(viewer)) = (faded, &open.viewer) {
            open.panel
                .orderWindow_relativeTo(NSWindowOrderingMode::Above, viewer.windowNumber());
        }
        Some(open.since)
    }) else {
        return;
    };
    // `AURORA_DEMO_SPLASH_HOLD`: on in front of the viewer until then
    let left = card::hold().map(|hold| hold.saturating_sub(since.elapsed())).unwrap_or_default();
    if !left.is_zero() && faded {
        let when = DispatchTime::try_from(left).unwrap_or(DispatchTime::NOW);
        if DispatchQueue::main().after(when, || close(true)).is_ok() {
            return;
        }
    }
    close(faded);
}

fn close(faded: bool) {
    let Some(Open { panel, .. }) = OPEN.take() else {
        return;
    };
    GONE.store(true, Ordering::Relaxed);
    if !faded {
        panel.close();
        // the start failed, and its message holds the main thread next:
        // off the screen now, not at a turn of the run loop
        CATransaction::flush();
        return;
    }
    let fading = panel.clone();
    let fade = RcBlock::new(move |context: std::ptr::NonNull<NSAnimationContext>| {
        // SAFETY: AppKit's context, for the length of the call.
        unsafe { context.as_ref() }.setDuration(FADE);
        fading.animator().setAlphaValue(0.0);
    });
    let done = RcBlock::new(move || panel.close());
    NSAnimationContext::runAnimationGroup_completionHandler(&fade, Some(&done));
}

/// Whether AppKit counts `window` as on the screen and not wholly covered.
fn seen(window: &NSWindow) -> bool {
    window.occlusionState().contains(NSWindowOcclusionState::Visible)
}

/// The splash's window, not on screen yet, its layer and the pixels of a
/// point there.
fn open(mtm: MainThreadMarker, screen: Option<Retained<NSScreen>>) -> Option<(Retained<NSWindow>, Retained<CALayer>, CGFloat)> {
    let screen = screen.or_else(|| NSScreen::mainScreen(mtm))?;
    let (area, scale) = (screen.frame(), screen.backingScaleFactor());
    let frame = centred(area);
    // SAFETY: a window made on the main thread (`mtm`), which lives as long
    // as it is held here, whether it is closed or not.
    let panel = unsafe {
        let panel = NSWindow::initWithContentRect_styleMask_backing_defer(
            mtm.alloc(),
            frame,
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        );
        panel.setReleasedWhenClosed(false);
        panel
    };
    panel.setTitle(&NSString::from_str(&crate::cli::window_title()));
    panel.setExcludedFromWindowsMenu(true);
    panel.setAnimationBehavior(NSWindowAnimationBehavior::None);
    // the system's shadow, around corners of the theme's radius
    panel.setOpaque(false);
    panel.setBackgroundColor(Some(&NSColor::clearColor()));
    panel.setHasShadow(true);

    let theme = crate::theme::Theme::default();
    let layer = CALayer::new();
    layer.setFrame(CGRect::new(CGPoint::new(0.0, 0.0), frame.size));
    layer.setContentsScale(scale);
    layer.setBackgroundColor(Some(&color(theme.palette().navy)));
    layer.setCornerRadius(CGFloat::from(theme.window_radius));
    layer.setMasksToBounds(true);
    let host = CALayer::new();
    host.addSublayer(&layer);
    let view = panel.contentView()?;
    // (the layer first: the view then hosts it, and leaves it alone)
    view.setLayer(Some(&host));
    view.setWantsLayer(true);
    Some((panel, layer, scale))
}

/// The splash's frame in the middle of a screen, on whole points.
fn centred(screen: CGRect) -> CGRect {
    let size = CGSize::new(f64::from(SIZE.x), f64::from(SIZE.y));
    let origin = CGPoint::new(
        (screen.origin.x + (screen.size.width - size.width) / 2.0).round(),
        (screen.origin.y + (screen.size.height - size.height) / 2.0).round(),
    );
    CGRect::new(origin, size)
}

/// The splash's thread: the card, drawn as the start goes on, until the
/// splash goes.
fn draw(canvases: &Receiver<Canvas>) {
    let mut card = Card::new();
    let Ok(Canvas { layer, scale, drawn }) = canvases.recv() else {
        return;
    };
    let size = [SIZE.x, SIZE.y].map(|points| (f64::from(points) * scale).round() as usize);
    let started = Instant::now();
    let mut next = Some(started);
    while !GONE.load(Ordering::Relaxed) {
        if card.set_step(super::step()) {
            next = Some(Instant::now());
        }
        if next.is_some_and(|t| Instant::now() >= t) {
            let delay = card.draw(input(started.elapsed(), scale), size);
            next = (delay < Duration::from_secs(1)).then(|| Instant::now() + delay);
            match picture(card.pixels(), size) {
                Some(picture) => {
                    CATransaction::begin();
                    CATransaction::setDisableActions(true);
                    // SAFETY: a layer's contents take a CGImage.
                    unsafe { layer.setContents(Some(as_object(&picture))) };
                    CATransaction::commit();
                    // (no run loop on this thread to send the transaction)
                    CATransaction::flush();
                }
                None => log::warn!("startup splash: a picture of it was not made"),
            }
            // (nobody listens after the first)
            let _ = drawn.send(());
        }
        std::thread::sleep(Duration::from_millis(16));
    }
    card.capture();
}

fn input(time: Duration, scale: CGFloat) -> egui::RawInput {
    let mut raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SIZE)),
        time: Some(time.as_secs_f64()),
        ..Default::default()
    };
    raw.viewports.entry(raw.viewport_id).or_default().native_pixels_per_point = Some(scale as f32);
    raw
}

/// The card's pixels (0x00RRGGBB) as an image of Core Graphics.
fn picture(pixels: &[u32], [width, height]: [usize; 2]) -> Option<CFRetained<CGImage>> {
    if width == 0 || pixels.len() != width * height {
        return None;
    }
    // SAFETY: the constant is Core Graphics'.
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))?;
    let bytes: Vec<u8> = pixels.iter().flat_map(|pixel| pixel.to_le_bytes()).collect();
    let provider = CGDataProvider::with_cf_data(Some(&CFData::from_bytes(&bytes)))?;
    // SAFETY: the provider holds its own copy of the `height` rows of
    // `width` pixels described here; there is no decode array.
    unsafe {
        CGImage::new(
            width,
            height,
            8,
            32,
            width * 4,
            Some(&space),
            CGBitmapInfo(CGImageByteOrderInfo::Order32Little.0 | CGImageAlphaInfo::NoneSkipFirst.0),
            Some(&provider),
            std::ptr::null(),
            false,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
    }
}

/// A Core Graphics image as the Objective-C object it also is.
fn as_object(image: &CGImage) -> &AnyObject {
    // SAFETY: on Apple systems every Core Foundation object is an
    // Objective-C object (toll-free bridging): the same pointer.
    unsafe { &*std::ptr::from_ref(image).cast::<AnyObject>() }
}

fn color(c: egui::Color32) -> CFRetained<CGColor> {
    let [r, g, b, a] = c.to_srgba_unmultiplied().map(|v| CGFloat::from(v) / 255.0);
    CGColor::new_srgb(r, g, b, a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_splash_opens_in_the_middle_of_the_viewers_screen() {
        // the main screen, and one to its left and lower, of odd points
        for (x, y, w, h) in [(0.0, 0.0, 1920.0, 1200.0), (-1513.0, -201.0, 1513.0, 983.0)] {
            let screen = CGRect::new(CGPoint::new(x, y), CGSize::new(w, h));
            let frame = centred(screen);
            assert_eq!((frame.size.width, frame.size.height), (420.0, 236.0));
            assert_eq!(frame.origin.x.fract(), 0.0);
            assert_eq!(frame.origin.y.fract(), 0.0);
            assert!((frame.origin.x + 210.0 - (x + w / 2.0)).abs() <= 0.5);
            assert!((frame.origin.y + 118.0 - (y + h / 2.0)).abs() <= 0.5);
        }
    }

    #[test]
    fn a_picture_keeps_the_colors_and_the_rows_of_the_card() {
        let pixels = [0x00FF0000, 0x0000FF00, 0x000000FF, 0x00102030, 0x00FFFFFF, 0x00000000];
        let image = picture(&pixels, [3, 2]).expect("an image");
        assert_eq!((CGImage::width(Some(&image)), CGImage::height(Some(&image))), (3, 2));
        assert_eq!(CGImage::alpha_info(Some(&image)), CGImageAlphaInfo::NoneSkipFirst);
        let data = CGDataProvider::data(CGImage::data_provider(Some(&image)).as_deref()).expect("its pixels");
        let bytes = data.to_vec();
        // blue, green, red, and one byte not read, from the top left
        assert_eq!(&bytes[..4], &[0x00, 0x00, 0xFF, 0x00]);
        assert_eq!(&bytes[12..16], &[0x30, 0x20, 0x10, 0x00]);
        assert!(picture(&pixels, [4, 2]).is_none(), "pixels missing");
        assert!(picture(&[], [0, 0]).is_none());
    }

    #[test]
    fn the_card_is_drawn_whole_at_the_screens_scale() {
        for scale in [1.0, 2.0] {
            let mut card = Card::new();
            let size = [SIZE.x, SIZE.y].map(|points| (f64::from(points) * scale) as usize);
            card.draw(input(Duration::ZERO, scale), size);
            let pixels = card.pixels();
            assert_eq!(pixels.len(), size[0] * size[1]);
            // the brand line along the top, from violet to teal, and the
            // title's ink as far down at every scale
            let p = crate::theme::Theme::default().palette();
            let near = |pixel: u32, c: egui::Color32| {
                [(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]
                    .iter()
                    .zip([c.r(), c.g(), c.b()])
                    .all(|(a, b)| a.abs_diff(b) < 24)
            };
            // the middle of the second point down, under the border's
            let line = (1.5 * scale) as usize * size[0];
            assert!(near(pixels[line + 8], p.violet), "{:06x}", pixels[line + 8]);
            assert!(near(pixels[line + size[0] - 8], p.teal), "{:06x}", pixels[line + size[0] - 8]);
            let title = |row: usize| pixels[row * size[0]..(row + 1) * size[0]].iter().any(|&pixel| near(pixel, p.ink));
            let rows: Vec<usize> = (0..size[1]).filter(|&row| title(row)).collect();
            let (first, last) = (rows[0] as f64 / scale, rows[rows.len() - 1] as f64 / scale);
            assert!(
                (90.0..125.0).contains(&first) && (110.0..140.0).contains(&last),
                "{first} to {last}"
            );
        }
    }
}
