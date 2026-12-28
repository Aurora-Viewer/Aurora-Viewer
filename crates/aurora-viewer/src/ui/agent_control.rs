//! The agents' control bar: several MCP agents share this logged-in viewer by
//! taking turns with the control lease (aurora_mcp::LeaseManager), and the
//! person at the viewer sees who is working and why, is asked first (Allow /
//! Not now), can take the viewer back, and chooses how it is shared: Ask me,
//! Let agents in (away), or Hold (no agent).
//!
//! Shown only while there is something to show: an agent working, asking or
//! waiting, or Hold on. Chat, IMs and everything else keep working beneath it.

use super::fonts;
use super::scroll_area::ScrollArea;
use super::widgets::{self, ActionKind, action_button};
use crate::theme::Palette;
use aurora_mcp::{ApprovalReason, ControlView, HumanMode, PendingApprovalView};
use egui::{RichText, Vec2};

const WIDTH: f32 = 380.0;
const BUTTON: Vec2 = Vec2::new(104.0, 28.0);
const MAX_TEXT_HEIGHT: f32 = 96.0;
const MAX_HEADING_HEIGHT: f32 = 52.0;

pub enum AgentControlAction {
    Allow(String),
    NotNow(String),
    ApproveAction(String),
    DenyAction(String),
    TakeBack,
    Mode(HumanMode),
}

fn minutes(secs: u64) -> String {
    secs.div_ceil(60).max(1).to_string()
}

fn heading(ctx: &egui::Context, text: impl Into<String>, size: f32, color: egui::Color32) -> RichText {
    RichText::new(text)
        .size(size)
        .family(fonts::semibold(ctx))
        .variation(b"wght", 600.0)
        .color(color)
}

fn bounded_label(ui: &mut egui::Ui, id_salt: &str, text: impl Into<String>, size: f32, color: egui::Color32) {
    ScrollArea::vertical()
        .id_salt(id_salt)
        .max_height(MAX_TEXT_HEIGHT)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(size).color(color));
        });
}

fn bounded_heading(ctx: &egui::Context, ui: &mut egui::Ui, id_salt: &str, text: impl Into<String>, size: f32, color: egui::Color32) {
    ScrollArea::vertical()
        .id_salt(id_salt)
        .max_height(MAX_HEADING_HEIGHT)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.label(heading(ctx, text, size, color));
        });
}

fn localized_approval_summary(reason: &ApprovalReason) -> String {
    match reason {
        ApprovalReason::PayAvatar { amount } => aurora_i18n::tr!("agent-control-reason-pay-avatar", amount = aurora_i18n::integer(*amount)),
        ApprovalReason::PayObject { local_id, amount } => aurora_i18n::tr!(
            "agent-control-reason-pay-object",
            local_id = local_id.to_string(),
            amount = aurora_i18n::integer(*amount)
        ),
        ApprovalReason::AssetUpload => aurora_i18n::tr!("agent-control-reason-asset-upload").into(),
        ApprovalReason::AssetUploadUi => aurora_i18n::tr!("agent-control-reason-asset-upload-ui").into(),
        ApprovalReason::ViewerLoginMenu => aurora_i18n::tr!("agent-control-reason-viewer-login-menu").into(),
        ApprovalReason::ScriptPromptGrant => aurora_i18n::tr!("agent-control-reason-script-prompt-grant").into(),
        ApprovalReason::ParcelEject => aurora_i18n::tr!("agent-control-reason-parcel-eject").into(),
        ApprovalReason::ParcelAccessListModify => aurora_i18n::tr!("agent-control-reason-parcel-access").into(),
        ApprovalReason::ParcelSetProperties => aurora_i18n::tr!("agent-control-reason-parcel-properties").into(),
        ApprovalReason::GiveInventory => aurora_i18n::tr!("agent-control-reason-give-inventory").into(),
        ApprovalReason::InventoryDelete => aurora_i18n::tr!("agent-control-reason-inventory-delete").into(),
        ApprovalReason::TaskItemRemove => aurora_i18n::tr!("agent-control-reason-task-item-remove").into(),
        ApprovalReason::RlvaExecute => aurora_i18n::tr!("agent-control-reason-rlva-execute").into(),
        ApprovalReason::PrimDelete => aurora_i18n::tr!("agent-control-reason-prim-delete").into(),
        ApprovalReason::ViewerLogin => aurora_i18n::tr!("agent-control-reason-viewer-login").into(),
        ApprovalReason::ViewerShutdown => aurora_i18n::tr!("agent-control-reason-viewer-shutdown").into(),
        ApprovalReason::ObjectDelete => aurora_i18n::tr!("agent-control-reason-object-delete").into(),
    }
}

pub fn show(
    ctx: &egui::Context,
    p: &Palette,
    view: &ControlView,
    pending_approval: Option<&PendingApprovalView>,
) -> Option<AgentControlAction> {
    let quiet = view.active.is_none()
        && view.asking.is_none()
        && view.queue.is_empty()
        && view.mode != HumanMode::Hold
        && pending_approval.is_none();
    if quiet {
        return None;
    }
    let mut out = None;
    egui::Area::new(egui::Id::unique("agent_control_bar"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_TOP, Vec2::new(0.0, 44.0))
        .constrain(true)
        .show(ctx, |ui| {
            widgets::overlay(ui, p, egui::Margin::same(12), |ui| {
                ui.set_width(WIDTH);
                if let Some(req) = pending_approval {
                    bounded_heading(
                        ctx,
                        ui,
                        "agent_control_approval_heading",
                        aurora_i18n::tr!("agent-control-approval", tool = req.tool.clone()),
                        13.5,
                        p.ink,
                    );
                    let summary = localized_approval_summary(&req.reason);
                    if !summary.is_empty() {
                        bounded_label(ui, "agent_control_approval_summary", summary, 12.0, p.ink);
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if action_button(ui, p, "check", aurora_i18n::tr!("agent-control-allow"), ActionKind::Primary, BUTTON).clicked() {
                            out = Some(AgentControlAction::ApproveAction(req.id.clone()));
                        }
                        if action_button(ui, p, "clock", aurora_i18n::tr!("agent-control-not-now"), ActionKind::Flat, BUTTON).clicked() {
                            out = Some(AgentControlAction::DenyAction(req.id.clone()));
                        }
                    });
                    if view.asking.is_some() || view.active.is_some() || view.mode == HumanMode::Hold {
                        widgets::divider(ui, p);
                    }
                }
                if let Some(ask) = &view.asking {
                    bounded_heading(
                        ctx,
                        ui,
                        "agent_control_asks_heading",
                        aurora_i18n::tr!("agent-control-asks", agent = ask.owner.clone()),
                        14.0,
                        p.ink,
                    );
                    let purpose = if ask.purpose.is_empty() {
                        aurora_i18n::tr!("agent-control-no-purpose").to_owned()
                    } else {
                        ask.purpose.clone()
                    };
                    bounded_label(ui, "agent_control_ask_purpose", purpose, 12.5, p.ink);
                    ui.label(
                        RichText::new(aurora_i18n::tr!("agent-control-minutes", minutes = minutes(ask.ttl_seconds)))
                            .size(11.5)
                            .color(p.muted),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if action_button(ui, p, "check", aurora_i18n::tr!("agent-control-allow"), ActionKind::Primary, BUTTON).clicked() {
                            out = Some(AgentControlAction::Allow(ask.owner.clone()));
                        }
                        if action_button(ui, p, "clock", aurora_i18n::tr!("agent-control-not-now"), ActionKind::Flat, BUTTON).clicked() {
                            out = Some(AgentControlAction::NotNow(ask.owner.clone()));
                        }
                    });
                    if let Some(secs) = view.asking_auto_in_secs {
                        let msg = if view.ask_deny_on_timeout {
                            aurora_i18n::tr!("agent-control-deny-in", seconds = secs.to_string())
                        } else {
                            aurora_i18n::tr!("agent-control-auto-in", seconds = secs.to_string())
                        };
                        ui.label(RichText::new(msg).size(11.0).color(p.muted_dim));
                    }
                    widgets::divider(ui, p);
                } else if let Some(active) = &view.active {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width(WIDTH - BUTTON.x - 12.0);
                            bounded_heading(
                                ctx,
                                ui,
                                "agent_control_working_heading",
                                aurora_i18n::tr!("agent-control-working", agent = active.owner.clone()),
                                13.5,
                                p.ink,
                            );
                            if !active.purpose.is_empty() {
                                bounded_label(ui, "agent_control_active_purpose", active.purpose.clone(), 12.0, p.ink);
                            }
                            ui.label(
                                RichText::new(aurora_i18n::tr!("agent-control-left", minutes = minutes(active.remaining_seconds)))
                                    .size(11.0)
                                    .color(p.muted),
                            );
                        });
                        if action_button(
                            ui,
                            p,
                            "hand-stop",
                            aurora_i18n::tr!("agent-control-take-back"),
                            ActionKind::Danger,
                            BUTTON,
                        )
                        .on_hover_text(aurora_i18n::tr!("agent-control-take-back-hint"))
                        .clicked()
                        {
                            out = Some(AgentControlAction::TakeBack);
                        }
                    });
                    widgets::divider(ui, p);
                } else if view.mode == HumanMode::Hold {
                    ui.label(heading(ctx, aurora_i18n::tr!("agent-control-held"), 13.0, p.ink));
                }
                let waiting: Vec<&str> = view
                    .queue
                    .iter()
                    .filter(|q| view.asking.as_ref().is_none_or(|a| a.owner != q.owner))
                    .map(|q| q.owner.as_str())
                    .collect();
                if !waiting.is_empty() {
                    bounded_label(
                        ui,
                        "agent_control_waiting",
                        aurora_i18n::tr!("agent-control-waiting", agents = waiting.join(", ")),
                        11.5,
                        p.muted,
                    );
                }
                ui.horizontal(|ui| {
                    for (mode, label) in [
                        (HumanMode::Ask, aurora_i18n::tr!("agent-control-mode-ask")),
                        (HumanMode::Auto, aurora_i18n::tr!("agent-control-mode-auto")),
                        (HumanMode::Hold, aurora_i18n::tr!("agent-control-mode-hold")),
                    ] {
                        if ui.selectable_label(view.mode == mode, label).clicked() && view.mode != mode {
                            out = Some(AgentControlAction::Mode(mode));
                        }
                    }
                });
            });
        });
    out
}
