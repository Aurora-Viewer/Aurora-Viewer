//! AccessKit user events from `accesskit_winit`, routed into egui.
//!
//! egui already builds an accessibility tree each frame. The platform
//! adapter (`egui_winit::State::init_accesskit`) sends
//! [`accesskit_winit::Event`] values on the event loop; this module turns
//! those into enable / disable / action requests. Splash and crash call
//! [`apply`] directly. The main window goes through [`crate::accesskit_tree`].

use accesskit_winit::WindowEvent as AccessKitWindowEvent;
use winit::window::WindowId;

/// What an AccessKit window event asks of egui, once the window matches.
#[derive(Debug)]
pub(crate) enum Route {
    /// A screen reader asked for the tree: build it from now on.
    Enable,
    /// A screen reader asked for an action on a node.
    Action(egui::accesskit::ActionRequest),
    /// The screen reader left: stop building the tree.
    Disable,
}

/// Keeps an AccessKit event only when it names our window.
pub(crate) fn for_window(event: accesskit_winit::Event, window_id: WindowId) -> Option<AccessKitWindowEvent> {
    (event.window_id == window_id).then_some(event.window_event)
}

/// Same filter with comparable ids, for unit tests that do not open a window.
#[cfg(test)]
pub(crate) fn for_matching_id<Id: PartialEq>(
    event_window: Id,
    ours: Id,
    window_event: AccessKitWindowEvent,
) -> Option<AccessKitWindowEvent> {
    (event_window == ours).then_some(window_event)
}

/// Turns a matching AccessKit window event into a route.
pub(crate) fn route(event: AccessKitWindowEvent) -> Route {
    match event {
        AccessKitWindowEvent::InitialTreeRequested => Route::Enable,
        AccessKitWindowEvent::ActionRequested(request) => Route::Action(request),
        AccessKitWindowEvent::AccessibilityDeactivated => Route::Disable,
    }
}

/// Whether this route counts as user input for the automatic away status.
///
/// Only a screen reader action (activate, focus, set value…) renews
/// `last_input`. Turning the tree on or off is not interaction.
pub(crate) fn renews_away(route: &Route) -> bool {
    matches!(route, Route::Action(_))
}

/// Applies a route to the egui context and, for actions, to egui-winit's state.
///
/// Returns whether the window should redraw.
pub(crate) fn apply(route: Route, ctx: &egui::Context, egui_state: &mut egui_winit::State) -> bool {
    match route {
        Route::Enable => {
            ctx.enable_accesskit();
            true
        }
        Route::Action(request) => {
            egui_state.on_accesskit_action_request(request);
            true
        }
        Route::Disable => {
            ctx.disable_accesskit();
            false
        }
    }
}

/// Applies a route that only needs the egui context (enable / disable) or
/// pushes an action onto a [`egui::RawInput`] (for tests without egui-winit).
#[cfg(test)]
pub(crate) fn apply_to_input(route: Route, ctx: &egui::Context, input: &mut egui::RawInput) -> bool {
    match route {
        Route::Enable => {
            ctx.enable_accesskit();
            true
        }
        Route::Action(request) => {
            input.events.push(egui::Event::AccessKitActionRequest(request));
            true
        }
        Route::Disable => {
            ctx.disable_accesskit();
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, Rect};

    fn named_nodes(update: &egui::accesskit::TreeUpdate) -> Vec<String> {
        update
            .nodes
            .iter()
            .filter_map(|(_, n)| n.label().or_else(|| n.description()).map(str::to_owned))
            .collect()
    }

    #[test]
    fn mismatched_window_id_is_ignored() {
        let event = AccessKitWindowEvent::InitialTreeRequested;
        assert!(for_matching_id(1u64, 2u64, event).is_none());
        assert!(for_matching_id(7u64, 7u64, AccessKitWindowEvent::AccessibilityDeactivated).is_some());
    }

    #[test]
    fn initial_tree_enables_accesskit_and_deactivation_disables_it() {
        let ctx = egui::Context::default();
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))),
            ..Default::default()
        };

        assert!(apply_to_input(route(AccessKitWindowEvent::InitialTreeRequested), &ctx, &mut input));
        let mut output = ctx.run_ui(input.clone(), |ui| {
            let _ = ui.button("Connect");
        });
        output.textures_delta.clear();
        let update = output.platform_output.accesskit_update.expect("tree after enable");
        assert!(!named_nodes(&update).is_empty(), "enabled AccessKit must name nodes");

        assert!(!apply_to_input(
            route(AccessKitWindowEvent::AccessibilityDeactivated),
            &ctx,
            &mut input
        ));
        let mut output = ctx.run_ui(input, |ui| {
            let _ = ui.button("Connect");
        });
        output.textures_delta.clear();
        assert!(
            output.platform_output.accesskit_update.is_none(),
            "deactivated AccessKit must stop the tree"
        );
    }

    #[test]
    fn action_requested_forwards_into_raw_input() {
        let ctx = egui::Context::default();
        let mut input = egui::RawInput::default();
        let request = egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::Click,
            target_tree: egui::accesskit::TreeId::ROOT,
            target_node: egui::Id::unique("accesskit-action-test").accesskit_id(),
            data: None,
        };
        assert!(apply_to_input(
            route(AccessKitWindowEvent::ActionRequested(request.clone())),
            &ctx,
            &mut input
        ));
        assert!(
            input.events.iter().any(|e| matches!(
                e,
                egui::Event::AccessKitActionRequest(r) if r.action == egui::accesskit::Action::Click
            )),
            "ActionRequested must become an egui AccessKit action event"
        );
    }

    #[test]
    fn only_an_action_renews_away() {
        assert!(!renews_away(&Route::Enable));
        assert!(!renews_away(&Route::Disable));
        let request = egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::Click,
            target_tree: egui::accesskit::TreeId::ROOT,
            target_node: egui::Id::unique("accesskit-away-test").accesskit_id(),
            data: None,
        };
        assert!(renews_away(&Route::Action(request)));
    }

    #[test]
    fn login_screen_builds_named_accesskit_nodes() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let p = crate::theme::Theme::default().palette();
        let icons = crate::ui::icons::Icons::load(&ctx, None);
        let mut settings = crate::settings::Settings::default();
        let mut form = crate::ui::login::LoginForm::default();
        let info = crate::ui::news::LoginInfo::preview_release("0.0.0");
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 720.0))),
            ..Default::default()
        };

        let mut names = Vec::new();
        for _ in 0..2 {
            let mut output = ctx.run_ui(raw.clone(), |ui| {
                let _ = crate::ui::login::show(ui, &p, &icons, None, &mut settings, &mut form, &info, None);
            });
            output.textures_delta.clear();
            let update = output
                .platform_output
                .accesskit_update
                .expect("login with AccessKit enabled must emit a tree");
            names = named_nodes(&update);
            if !names.is_empty() {
                break;
            }
        }
        assert!(!names.is_empty(), "login AccessKit tree must name controls");
    }

    #[test]
    fn preferences_builds_named_accesskit_nodes() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let p = crate::theme::Theme::default().palette();
        let icons = crate::ui::icons::Icons::load(&ctx, None);
        let mut settings = crate::settings::Settings::default();
        let mut st = crate::ui::options::OptionsUi::default();
        let mut open = true;

        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 800.0))),
                ..Default::default()
            },
            |ui| {
                crate::ui::options::show(ui.ctx(), &p, &icons, &mut settings, &mut st, &mut open);
            },
        );
        output.textures_delta.clear();
        // Preferences measures on the first frame; the second carries labels.
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 800.0))),
                ..Default::default()
            },
            |ui| {
                crate::ui::options::show(ui.ctx(), &p, &icons, &mut settings, &mut st, &mut open);
            },
        );
        output.textures_delta.clear();
        let update = output
            .platform_output
            .accesskit_update
            .expect("Preferences with AccessKit enabled must emit a tree");
        let names = named_nodes(&update);
        assert!(!names.is_empty(), "Preferences AccessKit tree must name controls");
    }
}
