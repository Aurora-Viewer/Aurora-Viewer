//! No-op stubs for `ui/chat/translation.rs` when built without the `translate` feature.

use super::{ChatUi, LineEnv};
use crate::theme::Palette;
use crate::world::ChatLine;

#[derive(Default)]
pub struct Translations;

impl Translations {
    pub fn follow(&mut self, _conversation: Option<uuid::Uuid>, _draft: &mut String) -> bool {
        false
    }

    pub fn lit(&self, _conversation: Option<uuid::Uuid>, _draft: &str) -> bool {
        false
    }
}

pub(super) fn under_line(_ui: &mut egui::Ui, _env: &mut LineEnv, _line: &ChatLine, _name: &str) {}

pub(super) fn width(_ui: &egui::Ui, _env: &LineEnv, _line: &ChatLine, _name: &str, _max: f32) -> f32 {
    0.0
}

pub(super) fn button(_ui: &mut egui::Ui, _resp: &egui::Response, _p: &Palette, _st: &mut ChatUi, _draft: &mut String, _field: egui::Id) {}

pub(super) fn demo_events(_ctx: &egui::Context, _frame: u64) -> Vec<egui::Event> {
    Vec::new()
}

pub(super) fn wanted(_st: &ChatUi) -> bool {
    false
}

pub(super) fn demo_type(_st: &mut ChatUi, _draft: &mut String) {}
