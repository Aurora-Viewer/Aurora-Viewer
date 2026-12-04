//! Files dragged from the system's file manager onto a viewer window (the
//! main one or a window of the interface outside it) go to the importer
//! (`imports::files::Dropped`); while they are over a window, a hint covers
//! it. At the login screen there is no inventory to upload into: a drop does
//! nothing there. winit hands these events over on Windows, macOS and X11;
//! Wayland sends none yet, so there the import window's buttons stay the way.
use super::*;

impl App {
    /// The system's drag of files, before any window reads the event. True
    /// when the event was one.
    pub(super) fn file_drop_event(&mut self, event: &WindowEvent) -> bool {
        let in_world = self.in_world();
        match event {
            WindowEvent::HoveredFile(_) if in_world => self.imports.drop_hovered(),
            WindowEvent::HoveredFile(_) => {}
            WindowEvent::HoveredFileCancelled => self.imports.drop_cancelled(),
            WindowEvent::DroppedFile(path) if in_world => self.imports.drop_file(path.clone()),
            WindowEvent::DroppedFile(_) => {
                log::info!("dropped files ignored outside the world");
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
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("file-drop-hint")));
        let screen = ctx.content_rect();
        painter.rect_filled(screen, 0.0, p.navy.gamma_multiply(0.55));
        painter.rect_stroke(
            screen.shrink(20.0),
            ctx.global_style().visuals.window_corner_radius,
            egui::Stroke::new(3.0, p.violet_light),
            egui::StrokeKind::Inside,
        );
        let center = screen.center();
        painter.text(
            center - egui::vec2(0.0, 6.0),
            egui::Align2::CENTER_BOTTOM,
            aurora_i18n::tr!("import-drop-title", count = count),
            egui::FontId::proportional(26.0),
            p.ink,
        );
        painter.text(
            center + egui::vec2(0.0, 6.0),
            egui::Align2::CENTER_TOP,
            aurora_i18n::tr!("import-drop-detail"),
            egui::FontId::proportional(15.0),
            p.muted,
        );
    }

    /// `AURORA_DEMO_IMPORTS=drop`: three of the demo's files dragged over
    /// the viewer, then dropped on it, as the system hands them over.
    fn demo_file_drop(&mut self) {
        if !self.demo || self.imports.demo_mode != "drop" {
            return;
        }
        let root = crate::imports::demo::drop_root();
        let files = ["texture-demo.png", "sound-demo.wav", "animation-demo.bvh"].map(|name| root.join(name));
        match self.frame_count {
            640 => files.iter().for_each(|path| {
                self.file_drop_event(&WindowEvent::HoveredFile(path.clone()));
            }),
            760 => files.into_iter().for_each(|path| {
                self.file_drop_event(&WindowEvent::DroppedFile(path));
            }),
            _ => {}
        }
    }
}
