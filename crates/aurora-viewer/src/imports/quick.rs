// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloaterimagepreview.cpp, newview/llviewermenufile.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The toolbar's quick imports (human request, 2026-11-25): "Import
//! textures", "Import materials" and "Import sounds" send the files picked
//! without the import list. A free upload starts at once, a paid one asks
//! once with its price, and images that could go up at 2048 × 2048 ask the
//! size with both prices, unless they are free and the settings send free
//! images at 2048 (`Preferences::quick_free_full_size`). Cancelling empties the files picked from the
//! queue. What cannot go up as it is (an error, a sound to cut, no price)
//! opens its type's import window instead. The upload itself is the import
//! window's (`start_confirmed`), in the Legacy Viewer's order and messages.
//!
//! With `Preferences::quick_preview` (human request, 2026-12-03; off by
//! default), "Import textures" opens the images' preview instead
//! (`Ask::Preview`), free uploads too, as Firestorm's upload_image opens
//! LLFloaterImagePreview (llviewermenufile.cpp, llfloaterimagepreview.cpp):
//! the picture, its name and description, its uploaded size, then Upload
//! (L$N) or Cancel. Free images that could go up at 2048 × 2048 start at 2048
//! there when `quick_free_full_size` is on.

use super::*;

/// Quick imports for these types; the others pick files for their window.
pub const QUICK: [Choice; 3] = [Choice::Texture, Choice::Material, Choice::Sound];

/// One quick import, from the files picked to the end of their upload.
pub struct Quick {
    pub choice: Choice,
    /// The file request of the pick.
    request: Uuid,
    /// The entries the pick loaded, once it did.
    ids: Option<Vec<Uuid>>,
    /// The question shown, while one is.
    pub ask: Option<Ask>,
    /// Sent: followed until it is uploaded, for a failure to show.
    sent: bool,
    /// The image the preview shows, an index in `ids`.
    pub shown: usize,
}

/// The question of a quick import.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// Its price (L$`cost` for `count` files).
    Price {
        count: usize,
        cost: i32,
        sound_pieces: Option<usize>,
    },
    /// The image size: L$`small` at 1024 × 1024, L$`large` at 2048 × 2048.
    Size { count: usize, small: i32, large: i32 },
    /// The images' preview, one at a time, with the price of them all
    /// (LLFloaterImagePreview).
    Preview { count: usize },
}

/// An answer to a quick import's question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// Upload, at 2048 × 2048 when `Some(true)`, 1024 × 1024 when
    /// `Some(false)`, at the size each file has otherwise.
    Upload(Option<bool>),
    Cancel,
}

/// An image larger than 1024 on a side: it goes up smaller at 1024.
fn could_be_large(entry: &Entry) -> bool {
    let large = |w: u32, h: u32| w.max(h) > 1024;
    match &entry.source {
        Some(Source::Texture(image) | Source::Stored(image, _)) => large(image.width, image.height),
        Some(Source::Material { images, .. }) => images
            .iter()
            .flatten()
            .filter(|image| image.asset.is_none())
            .any(|image| large(image.pixels.width, image.pixels.height)),
        _ => false,
    }
}

impl Quick {
    /// The file request of the pick.
    pub fn request(&self) -> Uuid {
        self.request
    }
}

impl Imports {
    /// Whether a file chooser may open now: nothing is read, sent, asked or
    /// waiting for a confirmation.
    pub fn can_pick(&self) -> bool {
        !self.busy() && self.pending_files.is_none() && !self.confirm && self.quick.is_none()
    }

    /// The toolbar's typed import buttons: the file chooser at once. The
    /// quick types go up without the list; the others, and a pick while
    /// another import is under way, open their window.
    pub fn import_type(&mut self, jobs: &crate::scene::jobs::Jobs, ctx: &egui::Context, options: import_texture::Options, choice: Choice) {
        let free = self.can_pick();
        if !free || !QUICK.contains(&choice) {
            self.open_type_window(ctx, choice);
        }
        if !free {
            return;
        }
        self.choose_type_files(jobs, ctx, options, choice);
        if QUICK.contains(&choice)
            && let Some(request) = self.pending_files
        {
            self.start_quick(choice, request);
        }
    }

    /// Follows the file request `request` as a quick import of `choice`.
    pub(super) fn start_quick(&mut self, choice: Choice, request: Uuid) {
        self.quick = Some(Quick {
            choice,
            request,
            ids: None,
            ask: None,
            sent: false,
            shown: 0,
        });
    }

    /// The picked files the quick import's question is about, and the one
    /// its preview shows.
    pub fn quick_preview(&self) -> Option<(Vec<Uuid>, Uuid)> {
        let quick = self.quick.as_ref().filter(|quick| matches!(quick.ask, Some(Ask::Preview { .. })))?;
        let ids: Vec<Uuid> = quick
            .ids
            .iter()
            .flatten()
            .copied()
            .filter(|id| self.entries.iter().any(|entry| entry.id == *id))
            .collect();
        let shown = *ids.get(quick.shown.min(ids.len().checked_sub(1)?))?;
        Some((ids, shown))
    }

    /// Shows the previous (`-1`) or next (`1`) image of the preview.
    pub fn quick_preview_step(&mut self, step: isize) {
        let count = self.quick_preview().map_or(0, |(ids, _)| ids.len());
        if let Some(quick) = &mut self.quick
            && count > 0
        {
            quick.shown = quick.shown.min(count - 1).saturating_add_signed(step).min(count - 1);
        }
    }

    /// The entries a pick loaded: those of a quick import are its own.
    pub(super) fn quick_loaded(&mut self, request: Uuid, entries: &[Entry]) {
        if let Some(quick) = &mut self.quick
            && quick.request == request
        {
            quick.ids = Some(entries.iter().map(|entry| entry.id).collect());
        }
    }

    /// Runs `body` on the entries `ids` alone: the others of the same type
    /// leave the selection meanwhile, and get their tick back after.
    pub(super) fn with_only<R>(&mut self, ids: &[Uuid], body: impl FnOnce(&mut Self) -> R) -> R {
        let mut others = Vec::new();
        for entry in &mut self.entries {
            if !ids.contains(&entry.id) && entry.selected {
                entry.selected = false;
                others.push(entry.id);
            }
        }
        let saved = self.only.replace(ids.to_vec());
        let result = body(self);
        self.only = saved;
        for entry in &mut self.entries {
            if others.contains(&entry.id) {
                entry.selected = true;
            }
        }
        result
    }

    /// The quick import's price with its files at `large` (2048 × 2048) or
    /// 1024 × 1024 (`Some(false)`), or as they are.
    pub(super) fn quick_estimate(&mut self, ids: &[Uuid], choice: Choice, prices: &Prices, large: Option<bool>) -> Option<Estimate> {
        if let Some(large) = large {
            self.set_quick_size(ids, large);
        }
        self.with_choice(choice, |imports| imports.with_only(ids, |imports| imports.estimate(prices)))
    }

    fn set_quick_size(&mut self, ids: &[Uuid], large: bool) {
        let limit = if large {
            ImageSizeLimit::Size2048
        } else {
            ImageSizeLimit::Size1024
        };
        let shared = self.load_preferences.limit_texture_size;
        for entry in self.entries.iter_mut().filter(|entry| ids.contains(&entry.id)) {
            entry.image_size_limit = limit;
            entry.sync_image_size(shared);
        }
    }

    /// Opens the quick import's window on what it could not send as it is.
    fn quick_to_window(&mut self, ctx: &egui::Context) {
        if let Some(quick) = self.quick.take() {
            self.open_type_window(ctx, quick.choice);
        }
    }

    /// Moves the quick import on, every frame: its question once the files
    /// are read, its upload when it is free, its window when they cannot go
    /// up as they are, or when one fails.
    pub fn advance_quick(
        &mut self,
        ctx: &egui::Context,
        world: &crate::world::World,
        inventory: &crate::ui::inventory::InventoryPreferences,
        prefs: &Preferences,
        prices: &Prices,
    ) {
        let Some(quick) = &self.quick else { return };
        if quick.ask.is_some() {
            // a file its preview could not read again: the window says why
            let failed: HashSet<Uuid> = self
                .entries
                .iter()
                .filter(|entry| {
                    let unread = entry.preview_error.is_some() && entry.source.as_ref().is_some_and(Source::lets_go);
                    unread || matches!(entry.status, Status::Error(_))
                })
                .map(|entry| entry.id)
                .collect();
            if quick.ids.iter().flatten().any(|id| failed.contains(id)) {
                self.quick_to_window(ctx);
            }
            return;
        }
        let (choice, sent) = (quick.choice, quick.sent);
        let Some(ids) = quick.ids.clone() else {
            // the chooser closed with nothing
            if self.pending_files != Some(quick.request) {
                self.quick = None;
            }
            return;
        };
        let ids: Vec<Uuid> = ids
            .into_iter()
            .filter(|id| self.entries.iter().any(|entry| entry.id == *id))
            .collect();
        let entries = || self.entries.iter().filter(|entry| ids.contains(&entry.id));
        if sent {
            // uploaded files leave the queue; one that failed, or that the
            // upload left behind, is shown in its window
            let left = !self.busy() && self.pending_confirmed.is_none() && entries().any(|entry| !matches!(entry.status, Status::Done(_)));
            if ids.is_empty() {
                self.quick = None;
            } else if entries().any(|entry| matches!(entry.status, Status::Error(_))) || left {
                self.quick_to_window(ctx);
            }
            return;
        }
        if ids.is_empty() {
            self.quick = None;
            return;
        }
        if entries().any(|entry| !matches!(entry.status, Status::Ready) || !choice.accepts(entry)) {
            self.quick_to_window(ctx);
            return;
        }
        let count = ids.len();
        // the demo's `quick-texture-preview…` turn it on for one launch, the
        // shared settings untouched
        let preview = prefs.quick_preview || self.demo_mode.starts_with("quick-texture-preview");
        if choice == Choice::Texture && preview {
            // free at 2048 too: the preview starts there when the settings say so
            if prefs.quick_free_full_size && entries().any(could_be_large) {
                let saved: Vec<(Uuid, ImageSizeLimit)> = entries().map(|entry| (entry.id, entry.image_size_limit)).collect();
                let free = self
                    .quick_estimate(&ids, choice, prices, Some(true))
                    .is_some_and(|estimate| estimate.cost == 0);
                if !free {
                    // paid at 2048: each image keeps the size it had
                    let shared = self.load_preferences.limit_texture_size;
                    for entry in &mut self.entries {
                        if let Some((_, limit)) = saved.iter().find(|(id, _)| *id == entry.id) {
                            entry.image_size_limit = *limit;
                            entry.sync_image_size(shared);
                        }
                    }
                }
            }
            if self.quick_estimate(&ids, choice, prices, None).is_none() {
                // no price: the window says why
                self.quick_to_window(ctx);
            } else if let Some(quick) = &mut self.quick {
                quick.shown = 0;
                quick.ask = Some(Ask::Preview { count });
            }
            return;
        }
        let ask = if matches!(choice, Choice::Texture | Choice::Material) && entries().any(could_be_large) {
            let small = self.quick_estimate(&ids, choice, prices, Some(false)).map(|estimate| estimate.cost);
            let large = self.quick_estimate(&ids, choice, prices, Some(true)).map(|estimate| estimate.cost);
            match (small, large) {
                // free at 2048 too: no question when the settings say so
                (Some(_), Some(0)) if prefs.quick_free_full_size => {
                    self.set_quick_size(&ids, true);
                    self.send_quick(ctx, world, inventory, prefs, prices);
                    return;
                }
                (Some(small), Some(large)) => Some(Ask::Size { count, small, large }),
                _ => None,
            }
        } else {
            match self.quick_estimate(&ids, choice, prices, None) {
                Some(Estimate { cost: 0, .. }) => {
                    self.send_quick(ctx, world, inventory, prefs, prices);
                    return;
                }
                Some(Estimate { cost, sound_pieces }) => Some(Ask::Price { count, cost, sound_pieces }),
                None => None,
            }
        };
        match ask {
            Some(ask) => {
                if let Some(quick) = &mut self.quick {
                    quick.ask = Some(ask);
                }
            }
            // no price: the window says why
            None => self.quick_to_window(ctx),
        }
    }

    /// The question's answer: the upload, or the files picked out of the
    /// queue.
    #[allow(clippy::too_many_arguments)]
    pub fn answer_quick(
        &mut self,
        answer: Answer,
        ctx: &egui::Context,
        jobs: &crate::scene::jobs::Jobs,
        world: &crate::world::World,
        inventory: &crate::ui::inventory::InventoryPreferences,
        prefs: &Preferences,
        prices: &Prices,
    ) {
        let Some(quick) = &mut self.quick else { return };
        quick.ask = None;
        let ids = quick.ids.clone().unwrap_or_default();
        match answer {
            Answer::Upload(size) => {
                if let Some(large) = size {
                    self.set_quick_size(&ids, large);
                }
                self.send_quick(ctx, world, inventory, prefs, prices);
            }
            Answer::Cancel => {
                self.quick = None;
                for id in ids {
                    if let Some(index) = self.entries.iter().position(|entry| entry.id == id) {
                        jobs.discard(self.entries.remove(index));
                    }
                }
                self.reconcile_active();
            }
        }
    }

    fn send_quick(
        &mut self,
        ctx: &egui::Context,
        world: &crate::world::World,
        inventory: &crate::ui::inventory::InventoryPreferences,
        prefs: &Preferences,
        prices: &Prices,
    ) {
        let Some(quick) = &mut self.quick else { return };
        quick.sent = true;
        let choice = quick.choice;
        let ids = quick.ids.clone().unwrap_or_default();
        self.message.clear();
        self.with_choice(choice, |imports| {
            imports.with_only(&ids, |imports| imports.start_confirmed(world, inventory, prefs, prices));
        });
        // refused before anything was sent (balance, names): the window
        // shows the reason
        if !self.message.is_empty() && !self.busy() && self.pending_confirmed.is_none() {
            self.quick_to_window(ctx);
        }
    }
}

#[cfg(test)]
#[path = "quick_tests.rs"]
mod tests;
