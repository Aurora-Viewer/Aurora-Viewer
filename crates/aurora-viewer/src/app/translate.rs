//! The local chat translation of the app (`crate::translate`): what a run
//! uses, and the model's state for Preferences. Each frame, before the
//! Conversations window, `Service::frame` follows it; after the window, the
//! translate button's menu is kept (app.rs, beside the GIF picker's). The
//! download of a model runs whatever the screen (`translate_download`),
//! and its offer's card shows with the other cards (`translate_offer_card`).
use super::*;
use crate::translate::{Env, catalog};
use crate::ui::options::translate_download::Ask;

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
        eff.outgoing_language = language;
    }
    if demo {
        for (&id, &rule) in &service.session_conversations {
            if rule.mode == crate::translate::ConversationMode::Default && rule.peer_language.is_none() {
                eff.conversations.remove(&id);
            } else {
                eff.conversations.insert(id, rule);
            }
        }
    }
    if demo && service.demo_off {
        eff.incoming = false;
    }
    // a model downloaded in the demo, for the run
    if demo
        && !eff.model_from_env
        && let Some(model) = &service.session_model
    {
        eff.model = Some(model.clone());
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
        let status = self.translation.status(&eff);
        let env = Env::get();
        self.options_ui.translate_model_env = env.model.as_ref().map(|p| p.display().to_string());
        self.options_ui.translate_model_session = self
            .translation
            .session_model
            .as_ref()
            .filter(|_| self.demo)
            .map(|p| p.display().to_string());
        // the catalogue's models there, the one in use (by its file's name:
        // the same model chosen by hand is not downloaded again)
        let models = crate::translate::models_dir(env);
        let dl = &mut self.options_ui.translate_download;
        dl.present = self.translation.download.present(&models);
        dl.state = self.translation.download.state();
        dl.in_use = eff
            .model
            .as_ref()
            .filter(|_| status != crate::ui::chat::translation::Status::MissingFile)
            .and_then(|path| {
                catalog::MODELS
                    .iter()
                    .find(|m| path.file_name() == Some(std::ffi::OsStr::new(m.file)))
            })
            .map(|m| m.id);
        self.options_ui.translate_status = status;
    }

    /// Each frame, whatever the screen: what Preferences asks of the
    /// download, its end (the model set), and the demo's parts.
    pub(super) fn translate_download(&mut self) {
        let env = Env::get();
        if self.demo && crate::demo::translate::active() {
            let frame = self.frame_count;
            if let Some(state) = crate::demo::translate::shown(frame) {
                self.translation.download.show(state);
            }
            if crate::demo::translate::fetch(frame) {
                // never from the network by itself: a server of this PC only
                if env.download_base.is_some() {
                    self.options_ui.translate_download.ask = Some(Ask::Start(catalog::recommended().id));
                } else {
                    log::warn!(
                        "translation: the demo's download needs {} (a server of this PC): nothing downloaded",
                        crate::translate::download::BASE_VARIABLE
                    );
                }
            }
            if crate::demo::translate::offer(frame) {
                self.translation.demo_offer = true;
            }
        }
        if let Some((model, mut rx)) = self.translation.license_fetch.take() {
            let expecting = matches!(
                self.options_ui.translate_download.license_modal,
                crate::ui::options::translate_download::LicenseModal::Fetching(m) if m.id == model.id
            );
            if expecting {
                match rx.try_recv() {
                    Ok(Ok(text)) => {
                        self.options_ui.translate_download.license_modal =
                            crate::ui::options::translate_download::LicenseModal::Text { model, text };
                    }
                    Ok(Err(failure)) => {
                        self.options_ui.translate_download.license_modal =
                            crate::ui::options::translate_download::LicenseModal::Failed { model, failure };
                    }
                    Err(tokio::sync::oneshot::error::TryRecvError::Empty) => {
                        self.translation.license_fetch = Some((model, rx));
                    }
                    Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {
                        self.options_ui.translate_download.license_modal = crate::ui::options::translate_download::LicenseModal::Failed {
                            model,
                            failure: crate::translate::download::Failure::Network,
                        };
                    }
                }
            }
        }
        if let Some(ask) = self.options_ui.translate_download.ask.take() {
            let models = crate::translate::models_dir(env);
            match ask {
                Ask::FetchLicense(id) => {
                    if let Some(model) = catalog::get(id) {
                        self.options_ui.translate_download.license_modal =
                            crate::ui::options::translate_download::LicenseModal::Fetching(model);
                        if let Some(client) = crate::translate::download::client() {
                            let (tx, rx) = tokio::sync::oneshot::channel();
                            // (a test server's too: `AURORA_TRANSLATE_DOWNLOAD_BASE`)
                            let url = crate::translate::download::license_url(model, env.download_base.as_deref());
                            let wake = self.egui_ctx.clone();
                            self.net.runtime().spawn(async move {
                                let res = crate::translate::download::fetch_text(&client, &url).await;
                                let _ = tx.send(res);
                                wake.request_repaint();
                            });
                            self.translation.license_fetch = Some((model, rx));
                        } else {
                            self.options_ui.translate_download.license_modal =
                                crate::ui::options::translate_download::LicenseModal::Failed {
                                    model,
                                    failure: crate::translate::download::Failure::Network,
                                };
                        }
                    }
                }
                Ask::Start(id) => {
                    if let Some(model) = catalog::get(id) {
                        let there = catalog::MODELS
                            .iter()
                            .position(|m| m.id == id)
                            .is_some_and(|i| self.translation.download.present(&models).get(i).copied().unwrap_or(false));
                        if there {
                            self.use_translation_model(model.path_in(&models));
                        } else {
                            self.translation
                                .download
                                .start(model, &models, env.download_base.as_deref(), self.net.runtime());
                        }
                    }
                }
                Ask::Use(id) => {
                    if let Some(model) = catalog::get(id) {
                        self.translation.download.clear();
                        self.use_translation_model(model.path_in(&models));
                    }
                }
                Ask::Cancel => self.translation.download.cancel(),
                Ask::Close => {
                    self.options_ui.translate_download.open = false;
                    self.translation.download.clear();
                }
            }
        }
        if let Some((_, Ok(path))) = self.translation.download.poll() {
            self.use_translation_model(path);
        }
    }

    /// The model file to use from now on: in the settings, or for the run
    /// alone in the demo (its settings are every demo's on this PC).
    fn use_translation_model(&mut self, path: std::path::PathBuf) {
        self.options_ui.translate_download.open = false;
        if self.demo {
            log::info!("translation: the demo uses the downloaded model for this run (not saved)");
            self.translation.session_model = Some(path);
            return;
        }
        let location = path.to_string_lossy().into_owned();
        if self.settings.translate.model != location {
            self.settings.translate.model = location;
            self.settings.save();
        }
    }

    /// The card that offers a model, once, when translation is used
    /// without one (in the demo, `AURORA_DEMO_TRANSLATE=…:offer` alone, its
    /// answer kept for the run), and while no other card asks.
    pub(super) fn translate_offer_card(&mut self, ctx: &egui::Context, p: &crate::theme::Palette) {
        let due = if self.demo {
            self.translation.demo_offer
        } else {
            !self.settings.translate.download_offered && self.translation.needs_model()
        };
        if !due || self.plugin_pack.asks() || self.updater.open || self.exit_prompt.open {
            return;
        }
        let Some(download) = ui::translate_offer::card(ctx, p, &self.skin.icons) else {
            return;
        };
        log::info!(
            "translation: the model download offered: {}",
            if download { "Download a model" } else { "Not now" }
        );
        if self.demo {
            self.translation.demo_offer = false;
        } else {
            self.settings.translate.download_offered = true;
            self.settings.save();
        }
        if download {
            ui::widgets::open_floater(&self.egui_ctx, ui::options::WINDOW, &mut self.panels.settings);
            self.options_ui.open_translation_download();
        }
    }
}
