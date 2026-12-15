// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llviewermenufile.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The typed ways into the import window: llviewermenufile.cpp's
//! upload_image, upload_sound and upload_anim entry points each open it on
//! their type's category, where the separate type floaters used to open.

use super::*;

impl Imports {
    /// A type's entry point (the toolbar's typed imports, a quick import that
    /// needs its window): the import window replaces the type windows (human
    /// design, 2026-11-28), shown on that type's category.
    pub fn open_type_window(&mut self, ctx: &egui::Context, choice: Choice) {
        if choice == Choice::Local {
            // the local previews are rows of the one queue (human design,
            // 2026-12-04): the window opens on everything and asks for the
            // files to show
            self.choice = Choice::Bulk;
            self.type_filters = [true; 5];
            self.pick_local = true;
        } else if let Some(index) = Self::type_index(choice) {
            self.choice = Choice::Bulk;
            self.type_filters = [false; 5];
            self.type_filters[index] = true;
        }
        self.tab = ui::Tab::Batch;
        self.active = None;
        self.open_window(ctx);
    }

    /// The row the import window shows, while it is open.
    pub fn active_ids(&self) -> impl Iterator<Item = Uuid> + '_ {
        self.open.then_some(self.active).flatten().into_iter()
    }

    /// Shown in the import window, or in the quick import's image preview:
    /// its preview is made.
    pub fn entry_visible(&self, id: Uuid) -> bool {
        (self.open && self.active == Some(id)) || self.quick_preview().is_some_and(|(_, shown)| shown == id)
    }

    pub fn with_choice<R>(&mut self, choice: Choice, body: impl FnOnce(&mut Self) -> R) -> R {
        let saved = std::mem::replace(&mut self.choice, choice);
        let result = body(self);
        self.choice = saved;
        result
    }
}
