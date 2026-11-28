//! The local chat translation of the app (`crate::translate`): what a run
//! uses, and the model's state for Preferences. Each frame, before the
//! Conversations window, `Service::frame` follows it; after the window, the
//! translate button's menu is kept (app.rs, beside the GIF picker's).
use super::*;

/// What this run translates: the settings, under `AURORA_TRANSLATE_MODEL`
/// and the demo's `AURORA_DEMO_TRANSLATE` (never written to them), and the
/// outgoing language the button's menu chose in the demo, for the session.
pub(super) fn effective(settings: &Settings, demo: bool, service: &crate::translate::Service) -> crate::translate::Effective {
    let mut eff = crate::translate::effective(
        &settings.translate,
        demo,
        crate::translate::Env::get(),
        aurora_i18n::grid_language(),
    );
    if let Some(language) = service.session_outgoing.filter(|_| demo) {
        eff.outgoing = language;
    }
    if demo && service.demo_off {
        eff.incoming = false;
    }
    eff
}

impl App {
    /// The model's state for Preferences › Chat › Translation, while it is
    /// open.
    pub(super) fn translate_options(&mut self) {
        if !self.panels.settings {
            return;
        }
        let eff = effective(&self.settings, self.demo, &self.translation);
        self.options_ui.translate_status = self.translation.status(&eff);
        self.options_ui.translate_model_env = crate::translate::Env::get().model.as_ref().map(|p| p.display().to_string());
    }
}
