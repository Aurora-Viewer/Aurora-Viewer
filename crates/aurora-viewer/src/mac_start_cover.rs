//! The start's cover on macOS. The other computers show the startup splash
//! (`splash/`), another process, while the renderer's start holds the main
//! thread; on a Mac that process would add a second icon to the Dock, and
//! the main window is on screen from its creation (Metal presents into a
//! visible layer), empty until its first frame. The first start after an
//! install or an update compiles every pipeline, tens of seconds on an
//! Apple GPU, and the window stayed empty all along.
//!
//! The cover is drawn by Core Animation over the window's view from its
//! creation: the logo, the name and the version, and the splash's bar and
//! line (`splash::progress`), which a thread of its own moves as the start
//! goes on. Core Animation lets layers that belong to no view change from
//! any thread, in a transaction of their own: the cover is made of such
//! layers only, laid over the view's layer and above the one Metal draws
//! into. It fades out on the window's first frame (`splash::shown`).
//!
//! The window keeps its size while the renderer's start holds the main
//! thread, and may change right after: one saved maximized is maximized
//! with its first frame (`window_show.rs`). The cover is laid out again
//! then ([`resized`]), through its fade too, from the bounds and the scale
//! of the layer it lies on, as raw-window-metal does for the layer Metal
//! draws into: an autoresizing mask would go wrong on bounds that are not
//! whole points.

use crate::splash::progress::{self, Bar};
use crate::theme::Theme;
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, MainThreadMarker};
use objc2_app_kit::{NSFont, NSImage, NSView};
use objc2_core_foundation::{CFRetained, CFType, CGFloat, CGPoint, CGRect, CGSize};
use objc2_core_graphics::CGColor;
use objc2_foundation::{NSArray, NSData, NSString};
use objc2_quartz_core::{CAGradientLayer, CALayer, CATextLayer, CATransaction, kCAAlignmentCenter, kCAGravityResizeAspect};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

const LOGO: f64 = 72.0;
const BAR: f64 = 320.0;
const BAR_HEIGHT: f64 = 6.0;
/// The fade to the first frame, as the loading screens' own (shorter: the
/// cover only hands over).
const FADE: f64 = 0.35;
/// Over the layer Metal draws into, which wgpu lays on the view's after the
/// cover.
const ABOVE_THE_FRAME: CGFloat = 1000.0;

/// The cover's layers.
struct Layers {
    root: Retained<CALayer>,
    logo: Retained<CALayer>,
    name: Retained<CATextLayer>,
    version: Retained<CATextLayer>,
    track: Retained<CALayer>,
    fill: Retained<CAGradientLayer>,
    line: Retained<CATextLayer>,
    shown_at: Instant,
    /// Fading out: done with the start's steps, still over the window.
    leaving: bool,
}

impl Layers {
    /// The column's rows, from the logo down (`rows`).
    fn column(&self) -> [&CALayer; 5] {
        [&self.logo, &self.name, &self.version, &self.track, &self.line]
    }

    /// Lays the cover out as the layer under it is now; false where it
    /// already was. On the main thread.
    fn fit(&self) -> bool {
        let Some(host) = self.root.superlayer() else {
            return false;
        };
        let (size, scale) = (host.bounds().size, host.contentsScale());
        if self.root.frame().size == size && self.line.contentsScale() == scale {
            return false;
        }
        CATransaction::begin();
        // (at once, where Core Animation would slide each layer to its place)
        CATransaction::setDisableActions(true);
        self.place(size, scale, host.contentsAreFlipped());
        CATransaction::commit();
        true
    }

    /// The layers' frames in a view of `size` points, `scale` pixels a
    /// point. The bar's fill is inside its track, which keeps its size.
    fn place(&self, size: CGSize, scale: CGFloat, flipped: bool) {
        let (w, h) = (size.width, size.height);
        self.root.setFrame(CGRect::new(CGPoint::new(0.0, 0.0), size));
        let widths = [LOGO, w, w, BAR, w];
        for ((layer, width), (y, height)) in self.column().into_iter().zip(widths).zip(rows(h, flipped)) {
            layer.setFrame(CGRect::new(CGPoint::new((w - width) / 2.0, y), CGSize::new(width, height)));
            layer.setContentsScale(scale);
        }
    }
}

// SAFETY: Core Animation's layers are safe to change from any thread inside
// an explicit transaction, as long as no view owns them: these are made
// here, laid on the view's layer, and only the mutex's holder touches them
// (the fade, on the main thread, is the last change of the two it takes out).
unsafe impl Send for Layers {}

static COVER: Mutex<Option<Layers>> = Mutex::new(None);

fn cover() -> MutexGuard<'static, Option<Layers>> {
    COVER.lock().unwrap_or_else(|e| e.into_inner())
}

/// The cover over `window`, once per run: the first window's start only (a
/// window made again after a lost GPU starts with its pipelines made).
/// Shown where the splash would be elsewhere (`splash::start_wanted_here`).
pub fn show(window: &winit::window::Window) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if !crate::splash::start_wanted_here() {
            return;
        }
        if MainThreadMarker::new().is_none() {
            log::warn!("macOS: not on the main thread, the start shows no cover");
            return;
        }
        let view = match window.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::AppKit(handle)) => handle.ns_view.as_ptr().cast::<NSView>(),
            _ => {
                log::warn!("macOS: the window has no AppKit view, the start shows no cover");
                return;
            }
        };
        // SAFETY: winit hands out the pointer of the live NSView it draws
        // into, and we are on the main thread.
        let view = unsafe { &*view };
        // (winit's view is layer-backed from its creation)
        let Some(host) = view.layer() else {
            log::warn!("macOS: the window's view has no layer, the start shows no cover");
            return;
        };
        let scale = view.window().map_or(1.0, |w| w.backingScaleFactor());
        let layers = make(view.bounds().size, scale, host.contentsAreFlipped());
        host.addSublayer(&layers.root);
        *cover() = Some(layers);
        // the main thread is held by the renderer's start from here: what
        // it laid out goes to the screen now, not at the next turn of its
        // run loop
        CATransaction::flush();
        log::info!("macOS: start cover shown");
        if let Err(error) = std::thread::Builder::new().name("start cover".into()).spawn(follow) {
            log::warn!("macOS: the start cover's bar stays still: {error}");
        }
    });
}

/// The window shows its first frame, or the start failed: the cover fades.
/// On the main thread.
pub fn hide() {
    let (root, fill) = {
        let mut guard = cover();
        let Some(layers) = guard.as_mut().filter(|l| !l.leaving) else {
            return;
        };
        layers.leaving = true;
        // (the first frame maximizes the window just before, and winit's
        // event of its new size comes after)
        layers.fit();
        log::info!("macOS: start cover off after {} ms", layers.shown_at.elapsed().as_millis());
        (layers.root.clone(), layers.fill.clone())
    };
    let gone = root.clone();
    let done = RcBlock::new(move || {
        gone.removeFromSuperlayer();
        // (never a wait for the lock: were `resized` to hold it, it would
        // drop the cover at the next change)
        if let Ok(mut cover) = COVER.try_lock() {
            *cover = None;
        }
    });
    CATransaction::begin();
    CATransaction::setAnimationDuration(FADE);
    // SAFETY: Core Animation copies the block and calls it on the main
    // thread once the fade has ended.
    unsafe { CATransaction::setCompletionBlock(Some(&done)) };
    set_fill(&fill, 1.0);
    root.setOpacity(0.0);
    CATransaction::commit();
}

/// The window's size or scale changed, as winit reports it: the cover, if
/// it is still there, follows. On the main thread.
pub fn resized() {
    let mut guard = cover();
    let Some(layers) = guard.as_ref() else {
        return;
    };
    if layers.root.superlayer().is_none() {
        // faded out
        *guard = None;
        return;
    }
    if layers.fit() {
        let size = layers.root.frame().size;
        log::info!("macOS: start cover laid out again, {} x {} points", size.width, size.height);
    }
}

/// The bar and its line as the start goes on, until the cover goes.
fn follow() {
    let mut bar = Bar::default();
    let mut last = String::new();
    loop {
        std::thread::sleep(Duration::from_millis(50));
        let guard = cover();
        let Some(layers) = guard.as_ref().filter(|l| !l.leaving) else {
            return;
        };
        let step = progress::step_of(crate::splash::viewer_phase(), aurora_render::start_progress::snapshot());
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

fn text(size: CGFloat, font: &NSFont, color: &CGColor) -> Retained<CATextLayer> {
    let layer = CATextLayer::new();
    // SAFETY: NSFont is toll-free bridged with CTFont, which a text layer takes.
    unsafe { layer.setFont(Some(&*std::ptr::from_ref(font).cast::<CFType>())) };
    layer.setFontSize(size);
    layer.setForegroundColor(Some(color));
    // SAFETY: the constant is Core Animation's.
    layer.setAlignmentMode(unsafe { kCAAlignmentCenter });
    layer
}

/// The rows of the cover's column: the logo, the name, the version, the bar
/// and the line, each as its distance from the bottom or the top edge the
/// layer counts from (`flipped`: from the top, as winit's view) and its
/// height. The column sits centred, a little high.
fn rows(height: f64, flipped: bool) -> [(f64, f64); 5] {
    let heights = [LOGO, 30.0, 20.0, BAR_HEIGHT, 20.0];
    let gaps = [12.0, 0.0, 28.0, 10.0];
    let column = heights.iter().sum::<f64>() + gaps.iter().sum::<f64>();
    let mut top = (height - column) / 2.0 - height * 0.04;
    let mut out = [(0.0, 0.0); 5];
    for (i, row) in heights.into_iter().enumerate() {
        out[i] = (if flipped { top } else { height - top - row }, row);
        top += row + gaps.get(i).copied().unwrap_or(0.0);
    }
    out
}

/// The cover for a view of `size` points, `scale` pixels a point.
fn make(size: CGSize, scale: CGFloat, flipped: bool) -> Layers {
    let p = Theme::default().palette();
    let root = CALayer::new();
    root.setBackgroundColor(Some(&color(p.navy)));
    root.setZPosition(ABOVE_THE_FRAME);

    let logo = CALayer::new();
    // SAFETY: the constant is Core Animation's.
    logo.setContentsGravity(unsafe { kCAGravityResizeAspect });
    let data = NSData::with_bytes(crate::app::LOGO_PNG);
    match NSImage::initWithData(NSImage::alloc(), &data) {
        // SAFETY: a layer's contents take an NSImage on macOS.
        Some(image) => unsafe { logo.setContents(Some(&image)) },
        None => log::warn!("macOS: the start cover has no logo (its image did not decode)"),
    }
    root.addSublayer(&logo);

    let ink = color(p.ink);
    let name = text(24.0, &NSFont::boldSystemFontOfSize(24.0), &ink);
    // SAFETY: a text layer takes an NSString.
    unsafe { name.setString(Some(&NSString::from_str("Aurora Viewer"))) };
    root.addSublayer(&name);

    let regular = NSFont::systemFontOfSize(14.0);
    let version = text(13.0, &regular, &color(p.muted_dim));
    // SAFETY: as above.
    unsafe { version.setString(Some(&NSString::from_str(aurora_version::version()))) };
    root.addSublayer(&version);

    let track = CALayer::new();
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

    let line = text(14.0, &regular, &color(p.muted));
    root.addSublayer(&line);

    let layers = Layers {
        root,
        logo,
        name,
        version,
        track,
        fill,
        line,
        shown_at: Instant::now(),
        leaving: false,
    };
    layers.place(size, scale, flipped);
    layers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_column_reads_from_the_logo_down_whichever_edge_the_layer_counts_from() {
        let h = 900.0;
        let down = rows(h, true);
        let up = rows(h, false);
        for pair in down.windows(2) {
            assert!(
                pair[0].0 + pair[0].1 <= pair[1].0,
                "from the top, each row starts under the one before: {down:?}"
            );
        }
        for (d, u) in down.iter().zip(up) {
            assert_eq!(d.1, u.1);
            // the same row, counted from the other edge
            assert!((d.0 + d.1 - (h - u.0)).abs() < 1e-9, "{d:?} {u:?}");
        }
        // centred a little high, and whole inside the view
        let (first, last) = (down[0], down[4]);
        assert!(first.0 > 0.0 && last.0 + last.1 < h);
        assert!(first.0 < h - (last.0 + last.1), "more room under the column than over it");
    }

    #[test]
    fn the_cover_follows_the_size_and_the_scale_of_what_it_lies_on() {
        let size = |w, h| CGSize::new(w, h);
        let host = CALayer::new();
        host.setFrame(CGRect::new(CGPoint::new(0.0, 0.0), size(1600.0, 900.0)));
        host.setContentsScale(2.0);
        let cover = make(size(1600.0, 900.0), 2.0, host.contentsAreFlipped());
        host.addSublayer(&cover.root);
        set_fill(&cover.fill, 0.5);
        assert!(!cover.fit(), "nothing changed");

        // a smaller window, then a full screen whose points are not whole,
        // then another screen's scale alone
        for (w, h, scale) in [(1000.0, 700.0, 2.0), (2056.5, 1290.5, 2.0), (2056.5, 1290.5, 1.0)] {
            host.setBounds(CGRect::new(CGPoint::new(0.0, 0.0), size(w, h)));
            host.setContentsScale(scale);
            assert!(cover.fit(), "{w} x {h} at {scale}");
            assert_eq!(cover.root.frame(), CGRect::new(CGPoint::new(0.0, 0.0), size(w, h)));
            // laid out as a cover made for that size
            let fresh = make(size(w, h), scale, host.contentsAreFlipped());
            for (layer, new) in cover.column().into_iter().zip(fresh.column()) {
                assert_eq!(layer.frame(), new.frame(), "{w} x {h}");
                assert!(
                    (layer.frame().origin.x * 2.0 + layer.frame().size.width - w).abs() < 1e-6,
                    "centred"
                );
            }
            for layer in [&*cover.logo, &cover.name, &cover.version, &cover.line] {
                assert_eq!(layer.contentsScale(), scale);
            }
            // the bar stays where the start is
            assert_eq!(cover.fill.frame().size.width, BAR / 2.0);
            assert!(!cover.fit(), "laid out once a change");
        }
    }
}
