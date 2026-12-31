//! Files dragged onto a viewer window from the system's file manager
//! (Explorer, Finder, a Linux file manager). They open in the import
//! window's batch, like the files its own picker chooses: images, sounds,
//! animations, materials and models, several at once, folders among them.
//! Nothing is uploaded before the window's own confirmation.
//!
//! Neither Firestorm nor the Second Life viewer has this: their window takes
//! only dropped SLURLs and URLs (LLViewerWindow::handleDragNDrop). Nothing
//! here is ported from them.
use super::*;
use std::collections::HashSet;

/// What a drag from the system carries over the viewer.
#[derive(Default)]
pub struct Dropped {
    /// Files dragged over a window and not dropped yet (the system
    /// announces each one).
    hovered: usize,
    /// Files dropped and not loaded yet. The system hands them over one
    /// event each, all before the next frame, which loads them as one batch.
    paths: Vec<PathBuf>,
    /// The same paths, so that a file dropped again while it waits is not
    /// listed twice.
    waiting: HashSet<PathBuf>,
    /// The import window was opened for these files while an upload or its
    /// confirmation held them back.
    shown: bool,
}

impl Imports {
    /// A file of a drag entered a window.
    pub fn drop_hovered(&mut self) {
        self.dropped.hovered += 1;
    }

    /// The drag left the window without dropping.
    pub fn drop_cancelled(&mut self) {
        self.dropped.hovered = 0;
    }

    /// A file of a drag was dropped on a window.
    pub fn drop_file(&mut self, path: PathBuf) {
        self.dropped.hovered = 0;
        // a new drop shows the window again
        self.dropped.shown = false;
        if self.dropped.waiting.insert(path.clone()) {
            self.dropped.paths.push(path);
        }
    }

    /// The number of files dragged over a window, for its hint.
    pub fn drop_hovering(&self) -> usize {
        self.dropped.hovered
    }

    /// Loads the files dropped since the last frame into the import window's
    /// batch. While another selection is read, an upload runs or its
    /// confirmation waits, the window opens on it and the files wait their
    /// turn, as the picker's buttons do. A toolbar quick import holds them
    /// too, from its question to the end of its upload, without the window:
    /// its answer must start its own upload, never one mixed with these.
    pub fn load_dropped(&mut self, jobs: &crate::scene::jobs::Jobs, ctx: &egui::Context, options: import_texture::Options) {
        if self.dropped.paths.is_empty() {
            return;
        }
        let quick = self.quick.is_some();
        if quick || self.busy() || self.pending_files.is_some() || self.confirm {
            // once: a window the user closes meanwhile stays closed
            if !quick && !std::mem::replace(&mut self.dropped.shown, true) {
                self.open_window(ctx);
                log::info!("dropped files wait for the import under way: {}", self.dropped.paths.len());
            }
            return;
        }
        // files that waited load into the window as the user left it
        let closed = std::mem::take(&mut self.dropped.shown) && !self.open;
        self.select_folder_batch();
        // a closed window is left alone, not opened and shut again: that would
        // forget its minimized state and queue it for the front and keyboard
        if !closed {
            self.open_window(ctx);
        }
        let paths = std::mem::take(&mut self.dropped.paths);
        self.dropped.waiting.clear();
        log::info!("dropped files to import: {}", paths.len());
        self.load_files(jobs, ctx, options, Choice::Bulk, false, Selection::Paths(paths));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drag_shows_its_files_until_it_leaves_or_drops() {
        let mut imports = Imports::default();
        imports.drop_hovered();
        imports.drop_hovered();
        assert_eq!(imports.drop_hovering(), 2);
        imports.drop_cancelled();
        assert_eq!(imports.drop_hovering(), 0);
        imports.drop_hovered();
        imports.drop_file("a.png".into());
        assert_eq!(imports.drop_hovering(), 0);
        assert_eq!(imports.dropped.paths, [PathBuf::from("a.png")]);
    }

    #[test]
    fn dropped_files_load_as_one_batch_once_the_importer_is_free() {
        let (jobs, _results) = crate::scene::jobs::Jobs::new();
        let ctx = egui::Context::default();
        let mut imports = Imports {
            choice: Choice::Local,
            confirm: true,
            ..Default::default()
        };
        for name in ["a.png", "b.wav", "c.bvh"] {
            imports.drop_file(name.into());
        }
        // a confirmation waits: the window shows it, the files wait
        imports.load_dropped(&jobs, &ctx, Default::default());
        assert!(imports.open);
        assert!(imports.pending_files.is_none());
        assert_eq!(imports.dropped.paths.len(), 3);
        imports.open = false;
        imports.load_dropped(&jobs, &ctx, Default::default());
        assert!(!imports.open, "the window opens once for files that wait");
        // a new drop shows it again
        imports.drop_file("d.png".into());
        imports.load_dropped(&jobs, &ctx, Default::default());
        assert!(imports.open);
        imports.confirm = false;
        imports.load_dropped(&jobs, &ctx, Default::default());
        assert!(imports.open);
        assert!(imports.pending_files.is_some());
        assert!(imports.dropped.paths.is_empty());
        assert_eq!(imports.choice, Choice::Bulk);
        assert_eq!(imports.tab, ui::Tab::Batch);
    }

    #[test]
    fn a_file_dropped_again_while_it_waits_is_listed_once() {
        let (jobs, _results) = crate::scene::jobs::Jobs::new();
        let ctx = egui::Context::default();
        let mut imports = Imports {
            confirm: true,
            ..Default::default()
        };
        for name in ["a.png", "b.wav", "a.png"] {
            imports.drop_file(name.into());
            imports.load_dropped(&jobs, &ctx, Default::default());
        }
        assert_eq!(imports.dropped.paths, [PathBuf::from("a.png"), PathBuf::from("b.wav")]);
        // loaded, it can be dropped again
        imports.confirm = false;
        imports.load_dropped(&jobs, &ctx, Default::default());
        imports.drop_file("a.png".into());
        assert_eq!(imports.dropped.paths, [PathBuf::from("a.png")]);
    }

    #[test]
    fn a_window_closed_while_files_wait_stays_closed() {
        let (jobs, _results) = crate::scene::jobs::Jobs::new();
        let ctx = egui::Context::default();
        let mut imports = Imports {
            confirm: true,
            ..Default::default()
        };
        imports.drop_file("a.png".into());
        imports.load_dropped(&jobs, &ctx, Default::default());
        assert!(imports.open);
        imports.open = false;
        imports.window_closed();
        imports.load_dropped(&jobs, &ctx, Default::default());
        assert!(!imports.open);
        assert!(imports.pending_files.is_some(), "the files still load");
        assert_eq!((imports.choice, imports.tab), (Choice::Bulk, ui::Tab::Batch), "into the batch");
    }
}
