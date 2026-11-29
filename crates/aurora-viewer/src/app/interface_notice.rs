//! The app's side of the modular interface's one-time notice
//! (`ui::toolbar::notice`): when it shows, its answer, and the editor's
//! "Previous interface".
use super::{App, Screen};
use crate::{theme::Palette, ui::toolbar::notice};

impl App {
    /// True when the settings changed. The notice is settled once per
    /// session, in the world, after the bars' migration
    /// (`Settings::migrate_toolbar`). The demo never shows it outside its
    /// scenario (AURORA_DEMO_TOOLBAR=notice) and never settles it: every
    /// test shares the demo's settings, and a notice over the screen would
    /// be in their captures.
    pub(super) fn interface_notice(&mut self, ctx: &egui::Context, p: &Palette) -> bool {
        let demo = if self.demo { notice::demo() } else { None };
        self.toolbar_ui.notice.previous = self.settings.toolbar_previous.is_some() || demo == Some(notice::Demo::Previous);
        let mut changed = false;
        if std::mem::take(&mut self.toolbar_ui.notice.restore) && self.settings.toolbar_previous.is_some() {
            // an interface loaded, for the editor's history: its undo puts
            // back the bars' base, the selected interface and the kept bars
            // with the bars
            let was = self.settings.clone();
            if notice::restore(&mut self.settings) {
                self.toolbar_ui.interface_loaded(&was, &self.settings);
                self.interface_replaced(ctx);
                changed = true;
            }
        }
        if !matches!(self.screen, Screen::World) || self.settings.toolbar.is_none() {
            return changed;
        }
        if !self.toolbar_ui.notice.checked {
            self.toolbar_ui.notice.checked = true;
            let layout = self.dock_layout.of(&self.skin.layout, self.settings.chat_bar.hides());
            if self.demo {
                self.toolbar_ui.notice.open = demo == Some(notice::Demo::Notice);
            } else if notice::due(&self.settings, layout) {
                self.toolbar_ui.notice.open = true;
            } else if !self.settings.interface_notice_seen {
                // an interface is already chosen or in place: nothing to announce
                self.settings.interface_notice_seen = true;
                self.settings.save();
            }
        }
        if !self.toolbar_ui.notice.open || !self.windows_drawn() {
            return changed;
        }
        let Some(answer) = notice::show(ctx, p) else {
            return changed;
        };
        self.toolbar_ui.notice.open = false;
        let layout = self.dock_layout.of(&self.skin.layout, self.settings.chat_bar.hides()).clone();
        // the offer taken is an interface loaded too
        let was = (answer == notice::Answer::Try).then(|| self.settings.clone());
        notice::answer(&mut self.settings, &layout, answer);
        if let Some(was) = was {
            self.toolbar_ui.interface_loaded(&was, &self.settings);
            self.interface_replaced(ctx);
            return true;
        }
        self.settings.save();
        changed
    }

    /// The bars were replaced as a whole, like a built-in interface chosen
    /// (`preset_request`).
    fn interface_replaced(&mut self, ctx: &egui::Context) {
        self.toolbar_ui.notecards.selection_changed();
        self.toolbar_ui.selected = None;
        egui::Popup::close_all(ctx);
        self.settings.save();
    }
}
