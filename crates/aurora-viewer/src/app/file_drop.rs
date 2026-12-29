//! Files dragged from the system's file manager onto a viewer window (the
//! main one or a window of the interface outside it) go to the importer
//! (`imports::files::Dropped`). While they are over a window, a hint covers
//! the main window; a detached window draws none, its drop still imports.
//! At the login screen, and while a login loads, there is no inventory to
//! upload into (nor a hint drawn), and the world-only views (UI off, the
//! Director's playback, the full-frame photo) draw no window to open: a drop does nothing there, rather than wait
//! unseen until the interface comes back. winit hands these events over on
//! Windows, macOS and X11; Wayland sends none yet, so there the import
//! window's buttons stay the way.
use super::*;

impl App {
    /// The system's drag of files, before any window reads the event. True
    /// when the event was one.
    pub(super) fn file_drop_event(&mut self, event: &WindowEvent) -> bool {
        // not while a login loads: the hint is drawn by the world screen alone
        let open = matches!(self.screen, Screen::World) && self.windows_drawn();
        match event {
            WindowEvent::HoveredFile(_) if open => self.imports.drop_hovered(),
            WindowEvent::HoveredFile(_) => {}
            WindowEvent::HoveredFileCancelled => self.imports.drop_cancelled(),
            WindowEvent::DroppedFile(path) if open => self.imports.drop_file(path.clone()),
            WindowEvent::DroppedFile(_) => {
                log::info!("dropped files ignored: no interface to import them in");
                self.imports.drop_cancelled();
            }
            _ => return false,
        }
        self.egui_ctx.request_repaint();
        true
    }

    /// The files dropped since the last frame into the import window, and
    /// the hint over the viewer while files are dragged over it.
    pub(super) fn show_file_drop(&mut self, ctx: &egui::Context, p: &Palette) {
        self.demo_file_drop();
        self.imports.load_dropped(&self.scene.jobs, ctx, self.settings.imports.texture());
        let count = self.imports.drop_hovering();
        if count == 0 {
            return;
        }
        // the shade and the card of the busy pause's notice (busy_pause.rs),
        // over the windows: the drop lands on the whole viewer, not on one of them
        let id = egui::Id::unique("file-drop-hint");
        ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, id)).rect_filled(
            ctx.content_rect(),
            0.0,
            p.navy.gamma_multiply(0.55),
        );
        egui::Area::new(id)
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::CENTER_CENTER)
            .fixed_pos(crate::ui::layout::work_area(ctx).center())
            .interactable(false)
            .show(ctx, |ui| {
                crate::ui::widgets::overlay(ui, p, egui::Margin::symmetric(24, 16), |ui| {
                    ui.vertical_centered(|ui| {
                        crate::ui::widgets::glyph(ui, "file-upload-filled", p.violet_light, 32.0);
                        ui.label(
                            egui::RichText::new(aurora_i18n::tr!("import-drop-title", count = count))
                                .size(20.0)
                                .color(p.ink),
                        );
                        ui.label(egui::RichText::new(aurora_i18n::tr!("import-drop-detail", count = count)).color(p.muted));
                    });
                });
            });
    }

    /// `AURORA_DEMO_IMPORTS=drop`: three of the demo's files dragged over
    /// the viewer, then dropped on it, as the system hands them over. The
    /// drag starts at frame 640, or later once the background job has
    /// written the files, and the drop comes 120 frames after it.
    fn demo_file_drop(&mut self) {
        if !self.demo || self.imports.demo_mode != "drop" {
            return;
        }
        let ready = self.imports.demo_drop_ready.load(std::sync::atomic::Ordering::Acquire);
        let imports = &mut self.imports;
        let Some(step) = demo_drop_step(&mut imports.demo_drop_from, &mut imports.demo_drop_sent, self.frame_count, ready) else {
            return;
        };
        let root = crate::imports::demo::drop_root();
        let files = ["texture-demo.png", "sound-demo.wav", "animation-demo.bvh"].map(|name| root.join(name));
        match step {
            DemoDrop::Hover => files.iter().for_each(|path| {
                self.file_drop_event(&WindowEvent::HoveredFile(path.clone()));
            }),
            DemoDrop::Drop => files.into_iter().for_each(|path| {
                self.file_drop_event(&WindowEvent::DroppedFile(path));
            }),
        }
    }
}

/// The demo's drag never starts before this frame (after the loading fade).
const DEMO_DROP_START: u64 = 640;
/// Frames between the demo's drag and its drop.
const DEMO_DROP_AFTER: u64 = 120;

/// One of the demo's two synthetic events.
#[derive(Debug, PartialEq, Eq)]
enum DemoDrop {
    Hover,
    Drop,
}

/// The event due on this pass, each returned once: the drag on the first
/// frame from `DEMO_DROP_START` on where the demo's files are written, the
/// drop `DEMO_DROP_AFTER` frames later.
fn demo_drop_step(from: &mut Option<u64>, sent: &mut u8, frame: u64, ready: bool) -> Option<DemoDrop> {
    if from.is_none() && ready && frame >= DEMO_DROP_START {
        *from = Some(frame);
    }
    let from = (*from)?;
    let step = match *sent {
        0 => DemoDrop::Hover,
        1 if frame >= from + DEMO_DROP_AFTER => DemoDrop::Drop,
        _ => return None,
    };
    *sent += 1;
    Some(step)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_demo_drop_waits_for_its_files() {
        let (mut from, mut sent) = (None, 0);
        assert_eq!(
            demo_drop_step(&mut from, &mut sent, 700, false),
            None,
            "files not written yet: no drag"
        );
        assert_eq!(demo_drop_step(&mut from, &mut sent, 705, true), Some(DemoDrop::Hover));
        assert_eq!(demo_drop_step(&mut from, &mut sent, 824, true), None);
        assert_eq!(
            demo_drop_step(&mut from, &mut sent, 825, true),
            Some(DemoDrop::Drop),
            "120 frames after the drag"
        );
    }

    #[test]
    fn the_demo_drop_never_starts_before_its_frame() {
        let (mut from, mut sent) = (None, 0);
        assert_eq!(demo_drop_step(&mut from, &mut sent, 10, true), None);
        assert_eq!(demo_drop_step(&mut from, &mut sent, DEMO_DROP_START, true), Some(DemoDrop::Hover));
    }

    #[test]
    fn a_frame_drawn_twice_sends_each_demo_event_once() {
        let (mut from, mut sent) = (None, 0);
        assert_eq!(demo_drop_step(&mut from, &mut sent, 640, true), Some(DemoDrop::Hover));
        assert_eq!(demo_drop_step(&mut from, &mut sent, 640, true), None);
        assert_eq!(demo_drop_step(&mut from, &mut sent, 760, true), Some(DemoDrop::Drop));
        assert_eq!(demo_drop_step(&mut from, &mut sent, 760, true), None);
    }
}
