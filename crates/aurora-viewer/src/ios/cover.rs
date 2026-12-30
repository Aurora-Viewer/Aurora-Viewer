//! The start's cover on iPadOS. A computer shows the startup splash
//! (`splash/`), another process, while the renderer's start holds the main
//! thread; an iPad app is one process, and the system's launch screen goes
//! as soon as winit makes the window, long before the first frame. The
//! first start after an install or an update compiles every pipeline, about
//! 20 s on an M5 iPad Pro, and the screen stayed black all along.
//!
//! The cover is drawn by Core Animation over the window from its creation:
//! the logo, the name and the version, and the splash's bar and line
//! (`splash::progress`), which a thread of its own moves as the start goes
//! on. Core Animation lets layers that belong to no view change from any
//! thread, in a transaction of their own: the cover is made of such layers
//! only, laid on the window's layer. It fades out on the window's first
//! frame (`splash::shown`).

use crate::splash::progress::{self, Bar, ViewerPhase};
use crate::theme::Theme;
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{CFRetained, CFType, CGFloat, CGPoint, CGRect, CGSize};
use objc2_core_graphics::CGColor;
use objc2_foundation::{NSArray, NSData, NSString};
use objc2_quartz_core::{CAGradientLayer, CALayer, CATextLayer, CATransaction, kCAAlignmentCenter, kCAGravityResizeAspect};
use objc2_ui_kit::{UIFont, UIImage, UIWindow};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const LOGO: f64 = 72.0;
const BAR: f64 = 320.0;
const BAR_HEIGHT: f64 = 6.0;
/// The fade to the first frame, as the loading screens' own (shorter: the
/// cover only hands over).
const FADE: f64 = 0.35;

/// The layers the thread moves.
struct Layers {
    root: Retained<CALayer>,
    fill: Retained<CAGradientLayer>,
    line: Retained<CATextLayer>,
    shown_at: Instant,
}

// SAFETY: Core Animation's layers are safe to change from any thread inside
// an explicit transaction, as long as no view owns them: these are made
// here, laid on the window's layer, and only the mutex's holder touches
// them.
unsafe impl Send for Layers {}

static COVER: Mutex<Option<Layers>> = Mutex::new(None);

/// The cover over `window`, once per run: the first window's start only (a
/// window made again after a lost GPU starts with its pipelines made).
pub(super) fn show(window: &UIWindow) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let layers = make(window);
        layers.root.setOpacity(1.0);
        *COVER.lock().unwrap_or_else(|e| e.into_inner()) = Some(layers);
        // the main thread is held by the renderer's start from here: what
        // it laid out goes to the screen now, not at the next turn of its
        // run loop
        CATransaction::flush();
        log::info!("iPadOS: start cover shown");
        if let Err(error) = std::thread::Builder::new().name("start cover".into()).spawn(follow) {
            log::warn!("iPadOS: the start cover's bar stays still: {error}");
        }
    });
}

/// The window shows its first frame, or the start failed: the cover fades.
/// On the main thread.
pub fn hide() {
    let Some(layers) = COVER.lock().unwrap_or_else(|e| e.into_inner()).take() else {
        return;
    };
    log::info!("iPadOS: start cover off after {} ms", layers.shown_at.elapsed().as_millis());
    let root = layers.root.clone();
    let done = RcBlock::new(move || root.removeFromSuperlayer());
    CATransaction::begin();
    CATransaction::setAnimationDuration(FADE);
    // SAFETY: Core Animation copies the block and calls it on the main
    // thread once the fade has ended.
    unsafe { CATransaction::setCompletionBlock(Some(&done)) };
    set_fill(&layers.fill, 1.0);
    layers.root.setOpacity(0.0);
    CATransaction::commit();
}

/// The bar and its line as the start goes on, until the cover goes.
fn follow() {
    let mut bar = Bar::default();
    let mut last = String::new();
    loop {
        std::thread::sleep(Duration::from_millis(50));
        let guard = COVER.lock().unwrap_or_else(|e| e.into_inner());
        let Some(layers) = guard.as_ref() else {
            return;
        };
        let step = progress::step_of(ViewerPhase::Starting, aurora_render::start_progress::snapshot());
        let fraction = bar.advance(step);
        let line = progress::line_with_share(fraction, &step.status());
        if line == last {
            continue;
        }
        CATransaction::begin();
        CATransaction::setAnimationDuration(0.3);
        set_fill(&layers.fill, fraction);
        CATransaction::commit();
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        // SAFETY: a text layer takes an NSString.
        unsafe { layers.line.setString(Some(&NSString::from_str(&line))) };
        CATransaction::commit();
        // (no run loop on this thread to send the transactions)
        CATransaction::flush();
        last = line;
    }
}

fn set_fill(fill: &CAGradientLayer, fraction: f32) {
    let width = BAR * f64::from(fraction.clamp(0.0, 1.0));
    fill.setFrame(CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(width, BAR_HEIGHT)));
}

fn color(c: egui::Color32) -> CFRetained<CGColor> {
    let [r, g, b, a] = c.to_srgba_unmultiplied().map(|v| CGFloat::from(v) / 255.0);
    CGColor::new_srgb(r, g, b, a)
}

/// A Core Foundation object as the Objective-C object it also is.
fn as_object<T: AsRef<CFType>>(value: &T) -> &AnyObject {
    let cf: &CFType = value.as_ref();
    // SAFETY: on Apple systems every Core Foundation object is an
    // Objective-C object (toll-free bridging): the same pointer.
    unsafe { &*std::ptr::from_ref(cf).cast::<AnyObject>() }
}

fn text(frame: CGRect, size: CGFloat, font: &UIFont, color: &CGColor, scale: CGFloat) -> Retained<CATextLayer> {
    let layer = CATextLayer::new();
    layer.setFrame(frame);
    // SAFETY: UIFont is toll-free bridged with CTFont, which a text layer takes.
    unsafe { layer.setFont(Some(&*std::ptr::from_ref(font).cast::<CFType>())) };
    layer.setFontSize(size);
    layer.setForegroundColor(Some(color));
    // SAFETY: the constant is Core Animation's.
    layer.setAlignmentMode(unsafe { kCAAlignmentCenter });
    layer.setContentsScale(scale);
    layer
}

fn make(window: &UIWindow) -> Layers {
    let p = Theme::default().palette();
    let bounds = window.bounds();
    let scale = window.contentScaleFactor();
    let (w, h) = (bounds.size.width, bounds.size.height);

    let root = CALayer::new();
    root.setFrame(bounds);
    root.setBackgroundColor(Some(&color(p.navy)));

    // the column: logo, name, version, bar, line, centred a little high
    let column = LOGO + 12.0 + 30.0 + 20.0 + 28.0 + BAR_HEIGHT + 10.0 + 20.0;
    let mut y = (h - column) / 2.0 - h * 0.04;
    let centred = |width: f64, height: f64, y: f64| CGRect::new(CGPoint::new((w - width) / 2.0, y), CGSize::new(width, height));

    let logo = CALayer::new();
    logo.setFrame(centred(LOGO, LOGO, y));
    // SAFETY: the constant is Core Animation's.
    logo.setContentsGravity(unsafe { kCAGravityResizeAspect });
    logo.setContentsScale(scale);
    let data = NSData::with_bytes(crate::app::logo_png());
    // SAFETY: the image's CGImage lives as long as the image, which the
    // layer's contents retain on their own.
    match UIImage::imageWithData(&data).and_then(|image| unsafe { image.CGImage() }) {
        Some(image) => unsafe { logo.setContents(Some(as_object(&image))) },
        None => log::warn!("iPadOS: the start cover has no logo (its image did not decode)"),
    }
    root.addSublayer(&logo);
    y += LOGO + 12.0;

    let ink = color(p.ink);
    let name = text(centred(w, 30.0, y), 24.0, &UIFont::boldSystemFontOfSize(24.0), &ink, scale);
    // SAFETY: a text layer takes an NSString.
    unsafe { name.setString(Some(&NSString::from_str("Aurora Viewer"))) };
    root.addSublayer(&name);
    y += 30.0;

    let regular = UIFont::systemFontOfSize(14.0);
    let version = text(centred(w, 20.0, y), 13.0, &regular, &color(p.muted_dim), scale);
    // SAFETY: as above.
    unsafe { version.setString(Some(&NSString::from_str(aurora_version::version()))) };
    root.addSublayer(&version);
    y += 20.0 + 28.0;

    let track = CALayer::new();
    track.setFrame(centred(BAR, BAR_HEIGHT, y));
    track.setBackgroundColor(Some(&color(p.raised)));
    track.setCornerRadius(CGFloat::from(crate::ui::widgets::TRACK_RADIUS));
    track.setMasksToBounds(true);
    let fill = CAGradientLayer::new();
    let (violet, teal) = (color(p.violet), color(p.teal));
    let colors = NSArray::from_slice(&[as_object(&violet), as_object(&teal)]);
    // SAFETY: a gradient layer takes an array of CGColors.
    unsafe { fill.setColors(Some(&colors)) };
    fill.setStartPoint(CGPoint::new(0.0, 0.5));
    fill.setEndPoint(CGPoint::new(1.0, 0.5));
    set_fill(&fill, 0.0);
    track.addSublayer(&fill);
    root.addSublayer(&track);
    y += BAR_HEIGHT + 10.0;

    let line = text(centred(w, 20.0, y), 14.0, &regular, &color(p.muted), scale);
    root.addSublayer(&line);

    window.layer().addSublayer(&root);
    Layers {
        root,
        fill,
        line,
        shown_at: Instant::now(),
    }
}
