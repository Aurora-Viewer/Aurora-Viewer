// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloaterpay.cpp, newview/llfloaterpay.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, payment confirmation)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Application bridge for the Pay windows (`ui/pay.rs`): the look chosen in
//! Preferences › Aurora, what they ask for, and the demo's scenario.

use super::*;
use crate::interaction::{Action, Refusal};
use ui::pay::PayAction;

impl App {
    pub(super) fn open_pay(&mut self, id: uuid::Uuid, group: bool) {
        if !self.pay_ui.open_if_allowed(id, group, &self.world) {
            self.world
                .system_notice(aurora_i18n::tr!("rlva-blocked"), crate::world::notice_topics::Topic::Warning);
        }
    }

    /// The Pay window of a resident or a group, and the payment to an object
    /// in the look chosen (`Settings::classic_pay_window`).
    pub(super) fn show_pay(&mut self, ctx: &egui::Context, p: &Palette, a: &mut UiActions) {
        if !self.world.rlva_can_pay() && self.pay_ui.close_resident() {
            self.world
                .system_notice(aurora_i18n::tr!("rlva-blocked"), crate::world::notice_topics::Topic::Warning);
        }
        if self.interactions.check_expired() {
            self.world
                .system_notice(Refusal::NoAnswer.text(), crate::world::notice_topics::Topic::Warning);
        }
        let classic = self.settings.classic_pay_window || self.pay_ui.demo_classic;
        let (confirm, threshold) = (self.settings.confirm_payments, self.settings.payment_confirm_threshold);
        let rules = ui::pay::Rules {
            classic,
            contactless: (self.settings.pay_contactless || self.pay_ui.demo_terminal) && !self.pay_ui.demo_button,
            confirm,
            threshold,
            reduce_motion: self.settings.reduce_motion,
        };
        // the window of a payment just made stays a moment for the terminal
        // of the Aurora look alone (`Interactions::paid`)
        if classic || !rules.contactless {
            self.interactions.paid = None;
        }
        let paying_object =
            self.interactions.dialog.as_ref().is_some_and(|d| d.target.action == Action::Pay) || self.interactions.paid.is_some();
        if paying_object && !classic {
            a.object_confirm = self
                .pay_ui
                .show_object(ctx, p, &mut self.interactions, &self.world, rules)
                .map(Some);
        } else {
            let amount_before = self.interactions.dialog.as_ref().map(|d| d.amount.clone());
            let answer = ui::object_actions::show(ctx, p, &mut self.interactions, &self.world);
            if self.interactions.dialog.as_ref().is_none_or(|d| d.target.action != Action::Pay)
                || self.interactions.dialog.as_ref().map(|d| d.amount.as_str()) != amount_before.as_deref()
            {
                self.pay_ui.object_confirm = None;
            }
            // PayConfirmation before a payment to an object (LLFloaterPay::onGive)
            match answer {
                Some(Some(amount)) if ui::pay::needs_confirmation(confirm, threshold, amount, self.world.balance, false) => {
                    let name = self
                        .interactions
                        .dialog
                        .as_ref()
                        .and_then(|d| d.props.as_ref())
                        .map(|props| props.name.clone())
                        .unwrap_or_default();
                    self.pay_ui.object_confirm = Some((amount, name));
                }
                other => a.object_confirm = other,
            }
            if let Some(amount) = self.pay_ui.show_object_confirm(ctx, p) {
                a.object_confirm = Some(Some(amount));
            }
        }
        let pics = (&self.avatar_pics, &self.ui_images);
        for action in self.pay_ui.show(ctx, p, &self.world, pics, rules) {
            match action {
                PayAction::Send(cmd) => self.send(*cmd),
                PayAction::BuyCurrency(missing) => {
                    self.open_buy_currency();
                    self.buy_currency_ui.set_amount(missing);
                }
                PayAction::Profile(id) => a.ctx_action = Some(ui::context::CtxAction::Profile(id)),
            }
        }
    }

    /// AURORA_DEMO_PAY=resident|short|confirm|sent|group|terminal|hold|button|classic
    /// (docs/TESTING.md): the Pay window in that state, Nova as the payee.
    /// An object's payment is AURORA_DEMO_ACTIONS=pay.
    pub(super) fn demo_pay(&mut self) {
        let Ok(mode) = std::env::var("AURORA_DEMO_PAY") else {
            return;
        };
        self.world.apply(NetEvent::Balance(1000));
        match mode.as_str() {
            // the group with an insignia
            "group" => self.pay_ui.demo(crate::demo::DEMO_GROUP2, "group"),
            mode => self.pay_ui.demo(crate::demo::DEMO_NOVA, mode),
        }
        self.panels.perf = false;
    }
}
