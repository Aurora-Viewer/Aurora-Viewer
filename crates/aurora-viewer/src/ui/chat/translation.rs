use super::LineEnv;
use crate::chat_translation::{Nearby, Outcome, Reading, Settings, Status};
use crate::theme::Palette;
use crate::ui::{
    context::{CtxAction, request},
    icons::Icons,
    menu, widgets,
};
use crate::world::ChatLine;
use aurora_i18n::tr;
use egui::{PopupCloseBehavior, RichText};
use uuid::Uuid;

#[derive(Default)]
pub(crate) struct Controls {
    ready: bool,
    pub(super) enabled: bool,
    automatic: bool,
    use_deepl: bool,
    offline: bool,
    target: String,
}

impl Controls {
    pub fn update(&mut self, settings: &Settings) {
        self.ready = settings.ready();
        self.enabled = settings.enabled;
        self.automatic = settings.automatic_nearby();
        self.use_deepl = settings.use_deepl;
        self.offline = false;
        self.target.clear();
        self.target.push_str(settings.target_language());
    }

    pub fn offline_demo(&mut self, use_deepl: bool) {
        self.ready = true;
        self.enabled = true;
        self.automatic = false;
        self.use_deepl = use_deepl;
        self.offline = true;
        self.target.clear();
        self.target.push_str("en");
    }

    pub(super) fn visible_in(&self, conversation: Option<Uuid>) -> bool {
        self.enabled && (!self.use_deepl || conversation.is_none())
    }
}

pub(super) fn toolbar(ui: &mut egui::Ui, p: &Palette, icons: &Icons, controls: &Controls, usage: &Nearby, nearby: bool) {
    let button = super::tool_resp(ui, p, icons, "language", controls.enabled).on_hover_text(tr!("ui-chat-translation-menu"));
    toolbar_menu(&button, p, controls, usage, nearby);
}

fn quota_colour(p: &Palette, status: Status) -> egui::Color32 {
    match status {
        Status::Normal => p.indigo_light,
        Status::Warning => p.amber,
        Status::Critical | Status::Exhausted => p.danger,
    }
}

fn quota_mark(button: &egui::Response, p: &Palette, usage: &Nearby) {
    let reading = usage.usage().map(|report| report.most_used());
    let status = if usage.quota_rejected() {
        Status::Exhausted
    } else {
        reading.map_or(Status::Normal, Reading::status)
    };
    if status == Status::Normal {
        return;
    }
    let painter = button.ctx.layer_painter(button.layer_id);
    let center = button.rect.right_top() + egui::vec2(-4.0, 4.0);
    let radius = 4.0;
    painter.circle(center, radius + 1.5, p.panel, egui::Stroke::NONE);
    painter.circle_stroke(center, radius, egui::Stroke::new(1.2, p.muted_dim));
    let percent = if usage.quota_rejected() {
        100
    } else {
        reading.and_then(Reading::percent).unwrap_or(0)
    };
    let points = (0..=24)
        .map(|step| {
            let angle = std::f32::consts::TAU * (step as f32 / 24.0) * (percent as f32 / 100.0) - std::f32::consts::FRAC_PI_2;
            center + egui::vec2(angle.cos(), angle.sin()) * radius
        })
        .collect();
    painter.add(egui::Shape::line(points, egui::Stroke::new(1.5, quota_colour(p, status))));
}

fn usage_number(value: u64) -> String {
    aurora_i18n::integer(i64::try_from(value).unwrap_or(i64::MAX))
}

fn usage_row(ui: &mut egui::Ui, p: &Palette, label: &str, reading: Reading) {
    let used = usage_number(reading.used);
    ui.add_space(4.0);
    ui.label(RichText::new(label).strong());
    if let (Some(limit), Some(percent)) = (reading.limit, reading.percent()) {
        let limit = usage_number(limit);
        let text = tr!(
            "ui-chat-quota-count",
            used = used.as_str(),
            limit = limit.as_str(),
            percent = percent
        );
        ui.label(RichText::new(text).small().color(p.muted));
        ui.add(
            egui::ProgressBar::new(percent as f32 / 100.0)
                .desired_width(ui.available_width())
                .desired_height(6.0)
                .fill(quota_colour(p, reading.status())),
        );
    } else {
        let text = tr!("ui-chat-quota-unlimited", used = used.as_str());
        ui.label(RichText::new(text).small().color(p.muted));
    }
    ui.add_space(4.0);
}

pub(super) fn toolbar_menu(button: &egui::Response, p: &Palette, controls: &Controls, usage: &Nearby, nearby: bool) {
    quota_mark(button, p, usage);
    menu::dropdown(button, p, PopupCloseBehavior::CloseOnClick, |ui| {
        ui.set_max_width(330.0);
        if menu::check(ui, p, "language", tr!("ui-options-chat-translation-on"), controls.enabled, true) {
            request(ui.ctx(), CtxAction::EnableChatTranslation(!controls.enabled));
        }
        if nearby {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(tr!("ui-options-chat-translation-provider"));
                let mut selected = usize::from(!controls.use_deepl);
                if widgets::segmented(ui, p, &mut selected, &[("DeepL", true), ("Azure", true)]) {
                    request(ui.ctx(), CtxAction::SelectChatTranslationProvider { use_deepl: selected == 0 });
                }
            });
        }
        if !controls.use_deepl
            && menu::check(
                ui,
                p,
                "message",
                tr!("ui-options-chat-translation-auto"),
                controls.automatic,
                controls.ready,
            )
        {
            request(ui.ctx(), CtxAction::AutoTranslateNearby(!controls.automatic));
        }
        let label = if controls.ready || controls.use_deepl {
            tr!("ui-chat-translation-settings")
        } else {
            tr!("ui-chat-translation-connect")
        };
        if menu::item(ui, p, "settings", label) {
            request(ui.ctx(), CtxAction::OpenChatTranslation);
        }
        ui.separator();
        if let Some(report) = usage.usage() {
            let label = if usage.usage_demo() {
                tr!("ui-chat-quota-demo")
            } else {
                tr!("ui-chat-quota-account")
            };
            usage_row(ui, p, label, report.account);
            if let Some(key) = report.key {
                usage_row(ui, p, tr!("ui-chat-quota-key"), key);
            }
            if !usage.usage_demo() {
                let hint = if usage.usage_stale() {
                    tr!("ui-chat-quota-stale")
                } else {
                    tr!("ui-chat-quota-delay")
                };
                ui.label(RichText::new(hint).small().color(p.muted));
            }
        } else if controls.use_deepl && controls.ready && !controls.offline {
            let hint = if usage.usage_stale() {
                tr!("ui-chat-quota-unavailable")
            } else {
                tr!("ui-chat-quota-loading")
            };
            ui.label(RichText::new(hint).color(p.muted));
        }
        if usage.quota_rejected() || usage.usage().is_some_and(|report| report.most_used().status() == Status::Exhausted) {
            ui.label(RichText::new(tr!("ui-chat-quota-next")).color(p.danger));
        }
        let count = usage_number(usage.characters() as u64);
        ui.label(RichText::new(tr!("ui-chat-translation-used", count = count.as_str())).color(p.muted));
        if controls.use_deepl {
            let hint = if controls.ready {
                tr!("ui-chat-translation-nearby-action")
            } else {
                tr!("ui-chat-translation-needs-setup")
            };
            ui.label(RichText::new(hint).small().color(p.muted));
            ui.label(RichText::new(tr!("ui-chat-translation-deepl-allowance")).small().color(p.muted));
            if menu::item(ui, p, "external-link", tr!("ui-chat-translation-deepl-usage")) {
                ui.ctx()
                    .open_url(egui::OpenUrl::new_tab("https://www.deepl.com/en/your-account/keys"));
            }
        } else {
            ui.label(RichText::new(tr!("ui-chat-translation-f0")).color(p.muted));
        }
        if !controls.use_deepl && menu::item(ui, p, "external-link", tr!("ui-chat-translation-azure-usage")) {
            ui.ctx().open_url(egui::OpenUrl::new_tab("https://portal.azure.com/"));
        }
    });
}

pub(super) fn message(
    ui: &mut egui::Ui,
    env: &LineEnv,
    controls: &Controls,
    conversation: Option<Uuid>,
    line: &ChatLine,
    (token, seq): (u64, u64),
    inset: f32,
) {
    if !controls.visible_in(conversation) || !controls.ready {
        return;
    }
    let worker = &env.world.chat_translation;
    let outcome = worker.outcome(token, seq);
    let pending = worker.pending(token, seq);
    let mut detected = None;
    let offer = !pending
        && !matches!(outcome, Some(Outcome::Translated(_) | Outcome::SameLanguage))
        && env.world.translation_text(conversation, line, true).is_some_and(|text| {
            let id = egui::Id::unique(("chat_translation_language", token, seq));
            detected = ui.ctx().data_mut(|data| {
                if let Some(cached) = data.get_temp::<Option<whatlang::Lang>>(id) {
                    return cached;
                }
                let source = crate::chat_translation::detect_source(text);
                data.insert_temp(id, source);
                source
            });
            !detected.is_some_and(|source| crate::chat_translation::targets_source(source, &controls.target))
        });
    if outcome.is_none() && !pending && !offer {
        return;
    }
    ui.horizontal_top(|ui| {
        ui.add_space((inset - 20.0).max(0.0));
        if let Some(Outcome::Translated(text)) = outcome {
            if let Some(texture) = env.icons.get("language") {
                ui.add(egui::Image::new((texture.id(), egui::Vec2::splat(15.0))).tint(env.p.indigo_light))
                    .on_hover_text(tr!("ui-chat-translation-translated"));
            }
            ui.add(
                egui::Label::new(
                    RichText::new(text)
                        .size(super::super::fonts::chat_size(ui.ctx(), 14.0))
                        .color(env.p.ink),
                )
                .wrap(),
            );
            return;
        }
        let tip = if controls.use_deepl {
            tr!("ui-chat-translate-deepl").to_owned()
        } else {
            detected.map_or_else(
                || tr!("ui-chat-translate-message").to_owned(),
                |source| tr!("ui-chat-translate-detected", language = source.name()),
            )
        };
        if offer && widgets::icon_button(ui, env.p, "language", &tip, true) {
            request(ui.ctx(), CtxAction::TranslateChatLine { conversation, token, seq });
        }
        let status = match outcome {
            Some(Outcome::SameLanguage) => Some(tr!("ui-chat-translation-same")),
            Some(Outcome::Credentials) if controls.use_deepl => Some(tr!("ui-chat-translation-deepl-credentials")),
            Some(Outcome::Credentials) => Some(tr!("ui-chat-translation-credentials")),
            Some(Outcome::InvalidRequest) => Some(tr!("ui-chat-translation-invalid-request")),
            Some(Outcome::Quota) => Some(tr!("ui-chat-translation-deepl-quota")),
            Some(Outcome::RateLimited) => Some(tr!("ui-chat-translation-rate-limit")),
            Some(Outcome::Unavailable) => Some(tr!("ui-chat-translation-unavailable")),
            _ if pending => Some(tr!("ui-chat-translation-pending")),
            _ => None,
        };
        if let Some(status) = status {
            ui.add(egui::Label::new(RichText::new(status).color(env.p.muted)).wrap());
        }
    });
}
