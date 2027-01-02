// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llbuycurrencyhtml.cpp, newview/llbuycurrencyhtml.h,
//   newview/llfloaterpay.cpp, newview/llfloaterpay.h,
//   llprimitive/lllslconstants.h, llinventory/lltransactiontypes.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, last amount paid, no
//     confirmation to pay oneself, pay message under @sendim and payment
//     confirmation)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The Pay window: L$ to a resident or a group, and the Aurora look of the
//! payment to an object. Port of LLFloaterPay (indra/newview/llfloaterpay.cpp,
//! floater_pay.xml, floater_pay_object.xml, originally LGPL 2.1):
//! - the quick amounts L$ 1, 5, 10, 20 (those of llSetPayPrice for an
//!   object), the free amount of nine digits and the payment message of a
//!   resident (127 bytes);
//! - the last amount paid filled in again (FIRE-16812);
//! - FSConfirmPayments: a confirmation above FSPaymentConfirmationThreshold,
//!   when the balance covers it and the payee is not ourselves (FIRE-24208);
//! - give_money: the Buy L$ window when the balance falls short.
//!
//! The Aurora look (the human's choice of the mockup, variant A) keeps the
//! window open until the server answers and says what was sent; Firestorm's
//! (`Settings::classic_pay_window`) closes at once, as floater_pay.xml does.
//!
//! With `Settings::pay_contactless` (Preferences › Just for fun, off by
//! default) the Aurora look pays with its contactless terminal instead of
//! its Pay button: `terminal.rs`.

use super::widgets::{self, ActionKind, DialogButton, Floater, Modal};
use crate::interaction::{Action, Interactions};
use crate::theme::Palette;
use crate::world::World;
use aurora_net::{NetCommand, NetEvent};
use egui::{Align, Layout, RichText, Sense, Vec2};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use uuid::Uuid;

mod terminal;

/// PAY_BUTTON_DEFAULT_0..3 (lllslconstants.h).
pub const QUICK_AMOUNTS: [i32; 4] = [1, 5, 10, 20];
/// max_length_bytes of floater_pay.xml's payment_message.
const MESSAGE_BYTES: usize = 127;
/// max_length_bytes of its amount field.
const AMOUNT_DIGITS: usize = 9;
/// TRANS_GIFT (lltransactiontypes.h).
const TRANS_GIFT: i32 = 5001;
/// TRANS_PAY_OBJECT.
const TRANS_PAY_OBJECT: i32 = 5008;
/// How long the window waits for the server before it says there is no answer.
const ANSWER_WAIT: Duration = Duration::from_secs(15);

/// The transactions remembered, so that one told twice answers once.
const RECENT_TRANSACTIONS: usize = 64;

const WIDTH: f32 = 380.0;
const BUTTON_H: f32 = 30.0;

fn money(amount: i32) -> String {
    format!("{} {}", aurora_i18n::currency(), aurora_i18n::integer(i64::from(amount.max(0))))
}

/// The width of the window whose body is `body` wide: the floater's margins
/// and outline around it. Given the body's width alone, the window grew to
/// hold its body while its title bar kept the width asked for, its buttons
/// 22 px short of the right edge.
fn window_width(ctx: &egui::Context, body: f32) -> f32 {
    body + widgets::floater_chrome(ctx).x
}

/// How the windows pay, from the Preferences.
#[derive(Clone, Copy, Debug)]
pub struct Rules {
    /// The Legacy look (`Settings::classic_pay_window`).
    pub classic: bool,
    /// The Aurora look pays with its terminal (`Settings::pay_contactless`):
    /// the click held on the card, instead of the Pay button.
    pub contactless: bool,
    /// FSConfirmPayments and FSPaymentConfirmationThreshold.
    pub confirm: bool,
    pub threshold: i32,
    /// Preferences › Accessibility › Reduce motion.
    pub reduce_motion: bool,
}

/// Where the window is in a payment.
#[derive(Clone, Debug, PartialEq)]
enum Stage {
    Edit,
    /// PayConfirmation is asked for this amount.
    Confirm(i32),
    /// MoneyTransferRequest sent; the MoneyBalanceReply is awaited.
    Sending {
        amount: i32,
        since: Instant,
    },
    /// No answer came in `ANSWER_WAIT`: the payment may have been made, and
    /// another one is made only after "Pay again".
    Unanswered {
        amount: i32,
    },
    /// The server took it; `balance` is the one it reported.
    Sent {
        amount: i32,
        balance: Option<i32>,
    },
    /// The server refused it, with its reason.
    Failed(String),
}

/// A payment sent whose answer no window waits for any more, or one to an
/// object: a late answer must not be taken for a newer payment's. It is kept
/// until its answer comes or the session ends, for no delay tells an answer
/// that is late from one that is lost. After a lost one, a newer payment alike
/// is left "may have been made", never told as accepted without its answer.
#[derive(Clone, Copy)]
struct Unanswered {
    /// Paid to an object, not given to a resident or a group.
    object: bool,
    /// Who gets the L$: an object's owner, or its group.
    to: Uuid,
    amount: i32,
}

impl Unanswered {
    fn new(object: bool, to: Uuid, amount: i32) -> Self {
        Self { object, to, amount }
    }

    fn alike(&self, object: bool, to: Uuid, amount: i32) -> bool {
        (self.object, self.to, self.amount) == (object, to, amount)
    }
}

/// How long an object's window waits for the new balance after its payment
/// left, its terminal saying "Sending", before it closes without more; and
/// how long it stays on "Payment accepted" before closing by itself. In
/// seconds of egui's time.
const OBJECT_ANSWER_WAIT: f64 = 5.0;
const OBJECT_ACCEPTED: f64 = 1.5;

/// The payment an object's window just made with its terminal.
#[derive(Default)]
struct Receipt {
    /// Who gets the L$ (`Unanswered::to`), once it is sent.
    to: Uuid,
    amount: i32,
    /// When the window began to show it.
    since: Option<f64>,
    /// The server took the payment.
    answered: bool,
    /// When the terminal began to say that it was accepted.
    accepted: Option<f64>,
}

/// A resident or a group being paid.
pub struct Payee {
    pub id: Uuid,
    pub group: bool,
    amount: String,
    message: String,
    stage: Stage,
    focus: bool,
}

/// What the window asks of the application.
#[derive(Debug)]
pub enum PayAction {
    Send(Box<NetCommand>),
    /// LLBuyCurrencyHTML::openCurrencyFloater for the L$ missing.
    BuyCurrency(i32),
    Profile(Uuid),
}

#[derive(Default)]
pub struct PayUi {
    pub payee: Option<Payee>,
    raise: bool,
    /// sLastAmount: the last amount paid, shared by every Pay window.
    last_amount: i32,
    /// A payment to an object waiting for its confirmation in Firestorm's
    /// look (PayConfirmation): the amount and the object's name.
    pub object_confirm: Option<(i32, String)>,
    /// The payee's profile picture (a resident) or insignia (a group), asked
    /// of the app while the Aurora look draws it.
    pub wanted_pics: HashSet<Uuid>,
    pub wanted_images: HashSet<Uuid>,
    /// The contactless terminals of the Aurora look, one per window: the
    /// resident's or the group's, and the object's.
    terminal: terminal::Terminal,
    object_terminal: terminal::Terminal,
    /// The object's window `object_terminal` belongs to: its object and
    /// when it opened.
    object_window: Option<(Uuid, Instant)>,
    /// The payment the object's window just made, while it stays to say
    /// what became of it.
    object_receipt: Option<Receipt>,
    /// The payments without an answer yet, oldest first, but the one the
    /// resident's window waits for (`Payee::stage`).
    unanswered: Vec<Unanswered>,
    /// The last transactions told, by id.
    recent: std::collections::VecDeque<Uuid>,
    /// The last balance seen: on a grid that names no transaction, the
    /// payment is what takes its amount off it.
    last_balance: Option<i32>,
    /// The server named the last payment and took it: no later refusal is
    /// its own.
    confirmed: bool,
    /// The answer of the window's own payment is still to come: "sent" may be
    /// told of the one before it ("Pay again").
    awaited: bool,
    /// This grid names its transactions: a balance without one, asked for
    /// something else, answers no payment.
    names_transactions: bool,
    /// AURORA_DEMO_PAY=hold: a hold drawn at this fraction, for captures.
    demo_hold: Option<f32>,
    /// AURORA_DEMO_PAY=button: the Pay button for this run, whatever
    /// `Settings::pay_contactless` says (a test never changes the settings
    /// every viewer shares).
    pub demo_button: bool,
    /// AURORA_DEMO_PAY=terminal or hold: the contactless terminal for this
    /// run, whatever `Settings::pay_contactless` says (off by default).
    pub demo_terminal: bool,
    /// AURORA_DEMO_PAY=classic: the Legacy look for this run, whatever
    /// `Settings::classic_pay_window` says.
    pub demo_classic: bool,
}

/// Textures by id: the profile pictures by avatar, the UI images by asset
/// (a group's insignia).
type Pictures<'a> = (&'a HashMap<Uuid, egui::TextureHandle>, &'a HashMap<Uuid, egui::TextureHandle>);

/// The amount typed, if it is a positive number (LLFloaterPay::onKeystroke).
fn parse_amount(text: &str) -> Option<i32> {
    text.trim().parse::<i32>().ok().filter(|v| *v > 0)
}

/// RLVa `@sendim` (LLFloaterPay::payDirectly): the payment message reaches
/// the payee like an IM, so it is greyed, and emptied, while we may not send
/// them one. The payment itself stays possible.
fn message_allowed(world: &World, payee: &mut Payee) -> bool {
    let allowed = world.rlva_allows_im("sendim", payee.id);
    if !allowed {
        payee.message.clear();
    }
    allowed
}

/// FSConfirmPayments: above the threshold, with the balance to cover it and
/// someone else to pay (LLFloaterPay::onGive).
pub fn needs_confirmation(confirm: bool, threshold: i32, amount: i32, balance: Option<i32>, to_self: bool) -> bool {
    confirm && amount > threshold && balance.is_some_and(|b| b >= amount) && !to_self
}

impl PayUi {
    /// Open a resident or group payment only when the current RLVa rules allow it.
    pub fn open_if_allowed(&mut self, id: Uuid, group: bool, world: &World) -> bool {
        if !world.rlva_can_pay() {
            return false;
        }
        self.open(id, group);
        true
    }

    /// LLFloaterPayUtil::payDirectly: a resident, or a group with `group`.
    pub fn open(&mut self, id: Uuid, group: bool) {
        self.leave_payee();
        self.raise = true;
        self.terminal = terminal::Terminal::default();
        self.payee = Some(Payee {
            id,
            group,
            amount: if self.last_amount > 0 {
                self.last_amount.to_string()
            } else {
                String::new()
            },
            message: String::new(),
            stage: Stage::Edit,
            focus: true,
        });
    }

    /// Close a resident/group payment not sent yet when RLVa's live
    /// restrictions forbid paying. A payment already sent (Sending, Sent,
    /// Failed) stays: its L$ went or the server answered, and closing it
    /// with the "restricted" notice would say the opposite. The Legacy
    /// Viewer only refuses to open LLFloaterPay and leaves an open one
    /// alone; closing an unsent one is stricter, never looser.
    pub fn close_resident(&mut self) -> bool {
        if !self
            .payee
            .as_ref()
            .is_some_and(|p| matches!(p.stage, Stage::Edit | Stage::Confirm(_)))
        {
            return false;
        }
        self.payee = None;
        self.raise = false;
        true
    }

    /// LLFloaterPay::give, or the Buy L$ window when the balance is short
    /// (give_money). The Aurora look waits for the server's answer.
    fn give(&mut self, amount: i32, world: &World, actions: &mut Vec<PayAction>) {
        let Some(payee) = self.payee.as_mut() else { return };
        if !world.rlva_can_pay() {
            payee.stage = Stage::Failed(aurora_i18n::tr!("rlva-blocked").into());
            return;
        }
        let balance = world.balance;
        match balance {
            Some(b) if b >= amount => {
                self.last_amount = amount;
                self.last_balance = Some(b);
                self.confirmed = false;
                self.awaited = true;
                actions.push(PayAction::Send(Box::new(NetCommand::PayResident {
                    to: payee.id,
                    group: payee.group,
                    amount,
                    message: payee.message.trim().to_owned(),
                })));
                payee.stage = Stage::Sending {
                    amount,
                    since: Instant::now(),
                };
            }
            _ => {
                actions.push(PayAction::BuyCurrency(amount - balance.unwrap_or(0).max(0)));
                payee.stage = Stage::Edit;
            }
        }
    }

    /// LLFloaterPay::onGive with the amount chosen.
    fn pay(&mut self, amount: i32, world: &World, confirm: bool, threshold: i32, actions: &mut Vec<PayAction>) {
        let Some(payee) = self.payee.as_mut() else { return };
        if !world.rlva_can_pay() {
            payee.stage = Stage::Failed(aurora_i18n::tr!("rlva-blocked").into());
            return;
        }
        let to_self = !payee.group && payee.id == world.agent_id;
        if needs_confirmation(confirm, threshold, amount, world.balance, to_self) {
            payee.stage = Stage::Confirm(amount);
        } else {
            self.give(amount, world, actions);
        }
    }

    /// Back to the login screen: a payment, open or without an answer, is
    /// that account's, and the next grid may answer in another way
    /// (`names_transactions`).
    pub fn session_over(&mut self) {
        *self = PayUi {
            demo_hold: self.demo_hold,
            demo_button: self.demo_button,
            demo_terminal: self.demo_terminal,
            demo_classic: self.demo_classic,
            ..PayUi::default()
        };
    }

    /// The resident's window goes, or pays again: an answer its payment still
    /// waits for is kept apart from the next one's.
    fn set_aside(&mut self) {
        let awaited = std::mem::take(&mut self.awaited);
        let Some(payee) = self.payee.as_ref() else { return };
        match payee.stage {
            Stage::Sending { amount, .. } | Stage::Unanswered { amount } => {
                self.unanswered.push(Unanswered::new(false, payee.id, amount));
            }
            Stage::Sent { amount, .. } if awaited => self.unanswered.push(Unanswered::new(false, payee.id, amount)),
            _ => {}
        }
    }

    /// "Pay again", after a payment sent, refused or without an answer.
    fn pay_again(&mut self) {
        self.set_aside();
        if let Some(payee) = self.payee.as_mut() {
            payee.stage = Stage::Edit;
            payee.focus = true;
        }
    }

    fn leave_payee(&mut self) {
        self.set_aside();
        self.payee = None;
    }

    /// A payment to an object just left (`Interactions::confirm`), RLVa
    /// having let it through.
    pub fn object_sent(&mut self, command: &NetCommand, state: &Interactions, world: &World) {
        let props = state.paid.as_ref().and_then(|d| d.props.as_ref());
        let (NetCommand::PayObject { amount, .. }, Some(props)) = (command, props) else {
            return;
        };
        let to = if props.owner_id.is_nil() { props.group_id } else { props.owner_id };
        self.last_balance = world.balance;
        self.unanswered.push(Unanswered::new(true, to, *amount));
        if let Some(shown) = self.object_receipt.as_mut() {
            shown.to = to;
        }
    }

    /// The outcome of a transaction (MoneyBalanceReply's TransactionInfo),
    /// once: a reply told again, by its id, answers no other payment.
    pub fn on_money(&mut self, event: &NetEvent, agent: Uuid) {
        let NetEvent::MoneyTransaction {
            id,
            success,
            kind,
            source,
            dest,
            amount,
            description,
            ..
        } = event
        else {
            return;
        };
        if !id.is_nil() {
            if self.recent.contains(id) {
                return;
            }
            if self.recent.len() >= RECENT_TRANSACTIONS {
                self.recent.pop_front();
            }
            self.recent.push_back(*id);
        }
        self.on_transaction(*success, *kind, *source == agent, *dest, *amount, description);
    }

    /// `mine`: the agent paid, not another resident one of our vendors.
    fn on_transaction(&mut self, success: bool, kind: i32, mine: bool, dest: Uuid, amount: i32, description: &str) {
        self.names_transactions = true;
        let object = kind == TRANS_PAY_OBJECT;
        if !mine || !(object || kind == TRANS_GIFT) {
            return;
        }
        // several alike: the answers come in the order of the payments
        let earlier = self.unanswered.iter().position(|sent| sent.alike(object, dest, amount));
        if let Some(earlier) = earlier {
            self.unanswered.remove(earlier);
        }
        let last = !self.unanswered.iter().any(|sent| sent.alike(object, dest, amount));
        if object {
            if let Some(shown) = self.object_receipt.as_mut() {
                shown.answered |= earlier.is_some() && success && last && (shown.to, shown.amount) == (dest, amount);
            }
            return;
        }
        let Some(payee) = self.payee.as_mut().filter(|payee| dest == payee.id) else {
            return;
        };
        match payee.stage {
            // "Pay again" is the same payment to the user: the success of the
            // first attempt is told at once, and the refusal of the second
            // one after it (not `confirmed`)
            Stage::Sending { amount: sent, .. } | Stage::Unanswered { amount: sent } | Stage::Sent { amount: sent, .. }
                if success && sent == amount =>
            {
                payee.stage = Stage::Sent { amount, balance: None };
                self.confirmed = earlier.is_none();
                self.awaited &= earlier.is_some();
            }
            // (an earlier one's refusal, or another amount's, says nothing of
            // this one)
            Stage::Sending { amount: sent, .. } | Stage::Unanswered { amount: sent } | Stage::Sent { amount: sent, .. }
                if !success && sent == amount && !self.confirmed && earlier.is_none() =>
            {
                payee.stage = Stage::Failed(description.to_owned());
                self.awaited = false;
            }
            _ => {}
        }
    }

    /// The new balance: on a grid that sends no TransactionInfo, one that
    /// went down by exactly a payment since the balance before it is that
    /// payment's answer. With several payments of that amount on the way it
    /// answers one of them, not known which: only the last debit of them
    /// tells, unless they are all the resident's of the window ("Pay again").
    /// A payment already answered shows its new balance.
    pub fn on_balance(&mut self, balance: i32) {
        let before = self.last_balance.replace(balance);
        let taken = before
            .and_then(|before| before.checked_sub(balance))
            .filter(|taken| *taken > 0 && !self.names_transactions);
        let Some(payee) = self.payee.as_mut() else {
            self.debited(taken, None);
            return;
        };
        match payee.stage {
            Stage::Sending { amount, .. } | Stage::Unanswered { amount } => {
                let to = payee.id;
                let others = self.unanswered.len();
                if self.debited(taken, Some((to, amount)))
                    && let Some(payee) = self.payee.as_mut()
                {
                    // (one before it answered: its own is still to come)
                    self.awaited = self.unanswered.len() < others;
                    payee.stage = Stage::Sent {
                        amount,
                        balance: Some(balance),
                    };
                }
                return;
            }
            Stage::Sent { amount, balance: None } => {
                payee.stage = Stage::Sent {
                    amount,
                    balance: Some(balance),
                }
            }
            _ => {}
        }
        self.debited(taken, None);
    }

    /// A debit on a grid that names no transaction: takes the payment it
    /// answers off those unanswered, and says whether it answers the one the
    /// resident's window waits for (`shown`: its payee and amount).
    fn debited(&mut self, taken: Option<i32>, shown: Option<(Uuid, i32)>) -> bool {
        let Some(amount) = taken else { return false };
        let alike = |sent: &Unanswered| sent.amount == amount;
        let shown = shown.filter(|(_, sent)| *sent == amount).map(|(to, _)| to);
        let mut others = self.unanswered.iter().filter(|sent| alike(sent));
        let only_shown = shown.is_some_and(|to| others.all(|sent| !sent.object && sent.to == to));
        // the window says "sent" of an earlier payment: its own, of this
        // amount, is one of those on the way too
        let own =
            self.awaited && matches!(&self.payee, Some(payee) if matches!(payee.stage, Stage::Sent { amount: sent, .. } if sent == amount));
        let first = self.unanswered.iter().position(alike);
        match first {
            Some(first) => {
                self.unanswered.remove(first);
            }
            None if own => self.awaited = false,
            None => return only_shown,
        }
        let last = shown.is_none() && !(own && self.awaited) && !self.unanswered.iter().any(alike);
        if let Some(receipt) = self.object_receipt.as_mut() {
            receipt.answered |= last && receipt.amount == amount;
        }
        only_shown
    }

    /// The window of the look chosen; `rules.classic`: floater_pay.xml.
    pub fn show(&mut self, ctx: &egui::Context, p: &Palette, world: &World, pics: Pictures, rules: Rules) -> Vec<PayAction> {
        let mut actions = Vec::new();
        if self.payee.is_some() {
            if std::mem::take(&mut self.raise) {
                widgets::expand_floater(ctx, if rules.classic { "pay_classic" } else { "pay" });
            }
            if rules.classic {
                self.show_classic(ctx, p, world, rules.confirm, rules.threshold, &mut actions);
            } else {
                self.show_aurora(ctx, p, world, pics, rules, &mut actions);
            }
        }
        actions
    }

    fn payee_name(world: &World, payee: &Payee) -> (String, String) {
        if payee.group {
            let name = world.groups.group(&payee.id).map(|g| g.name.clone()).unwrap_or_else(|| "…".into());
            (name, aurora_i18n::tr!("ui-pay-group-receives").into())
        } else {
            (world.social.display_name_of(&payee.id), world.social.name_of(&payee.id))
        }
    }

    /// The payee's picture: a resident's profile picture, a group's
    /// insignia; asked of the app until it is there (initials meanwhile).
    fn payee_picture<'a>(&mut self, world: &World, (avatars, images): Pictures<'a>) -> Option<&'a egui::TextureHandle> {
        let payee = self.payee.as_ref()?;
        if payee.group {
            let insignia = crate::ui::chat::group_insignia(world, &payee.id)?;
            self.wanted_images.insert(insignia);
            images.get(&insignia)
        } else {
            self.wanted_pics.insert(payee.id);
            avatars.get(&payee.id)
        }
    }

    fn show_aurora(&mut self, ctx: &egui::Context, p: &Palette, world: &World, pics: Pictures, rules: Rules, actions: &mut Vec<PayAction>) {
        let Rules {
            contactless,
            confirm,
            threshold,
            ..
        } = rules;
        let frozen = self.demo_hold;
        let picture = self.payee_picture(world, pics);
        let Some(payee) = self.payee.as_mut() else { return };
        if let Stage::Sending { amount, since } = payee.stage
            && since.elapsed() > ANSWER_WAIT
        {
            payee.stage = Stage::Unanswered { amount };
        }
        let center = ctx.content_rect().center();
        let title = if payee.group {
            aurora_i18n::tr!("ui-pay-group")
        } else {
            aurora_i18n::tr!("ui-pay-resident")
        };
        let mut open = true;
        let mut pay = None;
        let mut give = None;
        let mut close = false;
        let mut again = false;
        let (name, sub) = Self::payee_name(world, payee);
        let outer = window_width(ctx, WIDTH);
        Floater::new(
            "pay",
            title,
            egui::pos2(center.x - outer / 2.0, center.y - 200.0),
            Vec2::new(outer, 360.0),
        )
        .auto_height()
        .show(ctx, p, &mut open, |ui| {
            ui.set_width(WIDTH);
            ui.spacing_mut().item_spacing.y = 10.0;
            // the payee's card
            card(ui, p, |ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
                if payee.group {
                    widgets::avatar_picture(ui, p, rect, picture, &name, false);
                } else {
                    widgets::avatar_disc(ui, p, rect, picture, &name, false);
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(RichText::new(&name).size(14.0).strong().color(p.ink));
                    ui.add(egui::Label::new(RichText::new(&sub).size(11.5).color(p.muted)).truncate());
                });
                if !payee.group {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::icon_button(ui, p, "user-filled", aurora_i18n::tr!("common-view-profile"), true) {
                            actions.push(PayAction::Profile(payee.id));
                        }
                    });
                }
            });
            // (with the terminal the window keeps its fields, and the
            // terminal says where the payment is)
            match payee.stage.clone() {
                Stage::Sent { amount, balance } if !contactless => {
                    sent(ui, p, &name, amount, balance, &payee.message);
                    match widgets::dialog_buttons(
                        ui,
                        p,
                        &[
                            button("", aurora_i18n::tr!("ui-pay-again"), ActionKind::Flat, true),
                            button("", aurora_i18n::tr!("common-close"), ActionKind::Primary, true),
                        ],
                        BUTTON_H,
                    ) {
                        Some(0) => again = true,
                        Some(_) => close = true,
                        None => {}
                    }
                    return;
                }
                Stage::Sending { .. } if !contactless => {
                    ui.vertical_centered(|ui| {
                        ui.add_space(14.0);
                        ui.add(egui::Spinner::new().color(p.violet_light));
                        ui.label(RichText::new(aurora_i18n::tr!("ui-pay-sending")).color(p.muted));
                        ui.add_space(8.0);
                    });
                    return;
                }
                _ => {}
            }
            // greyed while the terminal's payment is on its way, and once
            // made, as while a payment has no answer
            let locked = contactless && matches!(payee.stage, Stage::Sending { .. } | Stage::Sent { .. })
                || matches!(payee.stage, Stage::Unanswered { .. });
            let amount_before = payee.amount.clone();
            let mut amount = None;
            let mut enter = false;
            ui.add_enabled_ui(!locked, |ui| {
                enter = amount_field(ui, p, &mut payee.amount, &mut payee.focus);
                amount = parse_amount(&payee.amount);
                // the quick amounts fill the field
                ui.columns(4, |cols| {
                    for (col, value) in cols.iter_mut().zip(QUICK_AMOUNTS) {
                        let on = amount == Some(value);
                        let kind = if on { ActionKind::Primary } else { ActionKind::Flat };
                        if widgets::action_button(col, p, "", &money(value), kind, Vec2::new(col.available_width(), 28.0)).clicked() {
                            payee.amount = value.to_string();
                        }
                    }
                });
                amount = parse_amount(&payee.amount);
                if !payee.group {
                    let enabled = message_allowed(world, payee);
                    ui.add_enabled(
                        enabled,
                        egui::TextEdit::singleline(&mut payee.message)
                            .hint_text(aurora_i18n::tr!("ui-pay-message-hint"))
                            .char_limit(MESSAGE_BYTES)
                            .desired_width(f32::INFINITY),
                    );
                    truncate_bytes(&mut payee.message, MESSAGE_BYTES);
                }
            });
            if payee.amount != amount_before {
                if matches!(payee.stage, Stage::Confirm(_)) {
                    payee.stage = Stage::Edit;
                }
                self.terminal.stop();
            }
            let after = amount.zip(world.balance).map(|(a, b)| b - a).filter(|_| !locked);
            ui.horizontal(|ui| {
                ui.label(RichText::new(aurora_i18n::tr!("ui-pay-balance")).size(12.0).color(p.muted));
                ui.label(
                    RichText::new(world.balance.map_or_else(|| "…".to_owned(), money))
                        .size(12.0)
                        .strong()
                        .color(p.ink),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(after) = after {
                        let text = if after < 0 { format!("−{}", money(-after)) } else { money(after) };
                        let color = if after < 0 { p.danger } else { p.ink };
                        ui.label(RichText::new(text).size(12.0).strong().color(color));
                        ui.label(RichText::new(aurora_i18n::tr!("ui-pay-after")).size(12.0).color(p.muted));
                    }
                });
            });
            let short = after.is_some_and(|a| a < 0);
            if short && let Some(missing) = after.map(|a| -a) {
                band(ui, p.danger, |ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(
                            RichText::new(aurora_i18n::tr!("ui-pay-missing", amount = money(missing)))
                                .strong()
                                .color(p.danger),
                        );
                        ui.label(RichText::new(aurora_i18n::tr!("ui-pay-missing-help")).size(11.5).color(p.muted));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::action_button(
                            ui,
                            p,
                            "shopping-cart-filled",
                            aurora_i18n::tr!("ui-pay-buy-currency"),
                            ActionKind::Primary,
                            Vec2::new(0.0, 26.0),
                        )
                        .clicked()
                        {
                            actions.push(PayAction::BuyCurrency(missing));
                        }
                    });
                });
            }
            if let Stage::Unanswered { amount } = payee.stage {
                band(ui, p.amber, |ui| {
                    let text = aurora_i18n::tr!("ui-pay-unanswered", amount = money(amount));
                    ui.add(egui::Label::new(RichText::new(text).color(p.ink)).wrap());
                });
                match widgets::dialog_buttons(
                    ui,
                    p,
                    &[
                        button("", aurora_i18n::tr!("ui-pay-again"), ActionKind::Flat, true),
                        button("", aurora_i18n::tr!("common-close"), ActionKind::Primary, true),
                    ],
                    BUTTON_H,
                ) {
                    Some(0) => again = true,
                    Some(_) => close = true,
                    None => {}
                }
                return;
            }
            if let Stage::Failed(reason) = &payee.stage {
                band(ui, p.danger, |ui| {
                    let text = if reason.is_empty() {
                        aurora_i18n::tr!("ui-pay-failed").to_owned()
                    } else {
                        reason.clone()
                    };
                    ui.add(egui::Label::new(RichText::new(text).color(p.danger)).wrap());
                });
            }
            if let Stage::Confirm(value) = payee.stage {
                band(ui, p.amber, |ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(
                            RichText::new(aurora_i18n::tr!("ui-pay-confirm", amount = money(value), name = name.clone()))
                                .strong()
                                .color(p.amber),
                        );
                        ui.label(
                            RichText::new(aurora_i18n::tr!("ui-pay-confirm-help", amount = money(threshold)))
                                .size(11.5)
                                .color(p.muted),
                        );
                    });
                });
                match widgets::dialog_buttons(
                    ui,
                    p,
                    &[
                        button("", aurora_i18n::tr!("common-no"), ActionKind::Flat, true),
                        button("coin-filled", aurora_i18n::tr!("common-pay"), ActionKind::Primary, true),
                    ],
                    BUTTON_H,
                ) {
                    Some(0) => payee.stage = Stage::Edit,
                    Some(_) => give = Some(value),
                    None => {}
                }
                return;
            }
            if contactless {
                // the terminal in the Pay button's place: the same payment,
                // under the same conditions, once the click was held
                let holder = world.social.display_name_of(&world.agent_id);
                let missing = after
                    .filter(|a| *a < 0)
                    .map(|a| aurora_i18n::tr!("ui-pay-missing", amount = money(-a)).to_owned());
                let received = match payee.stage {
                    Stage::Sent { amount, .. } => {
                        aurora_i18n::tr!("ui-pay-terminal-accepted-help", name = name.clone(), amount = money(amount)).to_owned()
                    }
                    _ => String::new(),
                };
                let status = match (&payee.stage, &missing) {
                    (Stage::Sending { .. }, _) => terminal::Status::Sending,
                    (Stage::Sent { .. }, _) => terminal::Status::Accepted(&received),
                    _ if amount.is_none() => terminal::Status::Blocked {
                        label: aurora_i18n::tr!("ui-pay-terminal-amount"),
                        text: aurora_i18n::tr!("ui-pay-terminal-amount-help"),
                        alert: false,
                    },
                    (_, Some(missing)) => terminal::Status::Blocked {
                        label: aurora_i18n::tr!("ui-pay-terminal-short"),
                        text: missing,
                        alert: true,
                    },
                    _ => terminal::Status::Ready,
                };
                let view = terminal::View {
                    amount: match payee.stage {
                        Stage::Sending { amount, .. } | Stage::Sent { amount, .. } => Some(amount),
                        _ => amount,
                    },
                    holder: &holder,
                    status,
                    reduce_motion: rules.reduce_motion,
                    frozen,
                };
                if self.terminal.show(ui, p, &view) {
                    pay = amount;
                }
                if matches!(payee.stage, Stage::Sent { .. }) {
                    match widgets::dialog_buttons(
                        ui,
                        p,
                        &[
                            button("", aurora_i18n::tr!("ui-pay-again"), ActionKind::Flat, true),
                            button("", aurora_i18n::tr!("common-close"), ActionKind::Primary, true),
                        ],
                        BUTTON_H,
                    ) {
                        Some(0) => again = true,
                        Some(_) => close = true,
                        None => {}
                    }
                } else {
                    // the Pay button holds the card in our place: the same
                    // hold, with nothing to keep pressed; Cancel takes the
                    // card back while it is on its way
                    let sending = matches!(payee.stage, Stage::Sending { .. });
                    let playing = self.terminal.playing();
                    let label = amount.map_or_else(
                        || aurora_i18n::tr!("common-pay").to_owned(),
                        |a| aurora_i18n::tr!("ui-pay-amount", amount = money(a)).to_owned(),
                    );
                    // a payment on its way is no longer cancelled by closing
                    let leave = if sending {
                        aurora_i18n::tr!("common-close")
                    } else {
                        aurora_i18n::tr!("common-cancel")
                    };
                    let can_pay = amount.is_some() && !short && !sending && !playing;
                    match widgets::dialog_buttons(
                        ui,
                        p,
                        &[
                            button("", leave, ActionKind::Flat, true),
                            button("coin-filled", &label, ActionKind::Primary, can_pay),
                        ],
                        BUTTON_H,
                    ) {
                        Some(0) if playing => self.terminal.stop(),
                        Some(0) => close = true,
                        Some(_) => self.terminal.play(),
                        None if enter && can_pay => self.terminal.play(),
                        None => {}
                    }
                }
                return;
            }
            let label = amount.map_or_else(
                || aurora_i18n::tr!("common-pay").to_owned(),
                |a| aurora_i18n::tr!("ui-pay-amount", amount = money(a)).to_owned(),
            );
            match widgets::dialog_buttons(
                ui,
                p,
                &[
                    button("", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, true),
                    button("coin-filled", &label, ActionKind::Primary, amount.is_some() && !short),
                ],
                BUTTON_H,
            ) {
                Some(0) => close = true,
                Some(_) => pay = amount,
                None if enter && !short => pay = amount,
                None => {}
            }
        });
        if again {
            self.pay_again();
        }
        if let Some(amount) = pay {
            self.pay(amount, world, confirm, threshold, actions);
        }
        if let Some(amount) = give {
            self.give(amount, world, actions);
        }
        if !open || close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) && ctx.memory(|m| m.focused().is_none()) {
            widgets::closed_by_user(ctx, "pay");
            self.leave_payee();
        }
    }

    /// floater_pay.xml: the payee, the 2 × 2 quick amounts that pay at once,
    /// the free amount, the message, Pay and Cancel; closed on giving.
    fn show_classic(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        world: &World,
        confirm: bool,
        threshold: i32,
        actions: &mut Vec<PayAction>,
    ) {
        let Some(payee) = self.payee.as_mut() else { return };
        let center = ctx.content_rect().center();
        let title = if payee.group {
            aurora_i18n::tr!("ui-pay-classic-group")
        } else {
            aurora_i18n::tr!("ui-pay-classic-resident")
        };
        let (name, _) = Self::payee_name(world, payee);
        let mut open = true;
        let mut pay = None;
        let mut cancel = false;
        let mut give = None;
        let outer = window_width(ctx, 300.0);
        Floater::new(
            "pay_classic",
            title,
            egui::pos2(center.x - outer / 2.0, center.y - 130.0),
            Vec2::new(outer, 260.0),
        )
        .auto_height()
        .show(ctx, p, &mut open, |ui| {
            ui.set_width(300.0);
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal(|ui| {
                ui.label(RichText::new(aurora_i18n::tr!("ui-pay-classic-pay")).color(p.muted));
                if ui.link(RichText::new(&name).color(p.violet_light)).clicked() && !payee.group {
                    actions.push(PayAction::Profile(payee.id));
                }
            });
            let half = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
            egui::Grid::new("pay_classic_quick")
                .num_columns(2)
                .spacing(Vec2::new(8.0, 6.0))
                .show(ui, |ui| {
                    for (i, value) in QUICK_AMOUNTS.into_iter().enumerate() {
                        if widgets::flat_button_sized(ui, p, &money(value), Vec2::new(half, 24.0)).clicked() {
                            pay = Some(value);
                        }
                        if i % 2 == 1 {
                            ui.end_row();
                        }
                    }
                });
            ui.horizontal(|ui| {
                ui.label(aurora_i18n::tr!("ui-object-actions-or-choose-an-amount"));
                let amount_before = payee.amount.clone();
                widgets::restricted_text_field(ui, true, &mut payee.amount, widgets::TextPolicy::Digits, |b, _| {
                    egui::TextEdit::singleline(b).char_limit(AMOUNT_DIGITS).desired_width(90.0)
                });
                if payee.amount != amount_before && matches!(payee.stage, Stage::Confirm(_)) {
                    payee.stage = Stage::Edit;
                }
            });
            if !payee.group {
                let enabled = message_allowed(world, payee);
                ui.horizontal(|ui| {
                    ui.label(aurora_i18n::tr!("ui-pay-classic-message"));
                    ui.add_enabled(
                        enabled,
                        egui::TextEdit::singleline(&mut payee.message)
                            .char_limit(MESSAGE_BYTES)
                            .desired_width(f32::INFINITY),
                    );
                    truncate_bytes(&mut payee.message, MESSAGE_BYTES);
                });
            }
            let amount = parse_amount(&payee.amount);
            match widgets::dialog_buttons(
                ui,
                p,
                &[
                    button("", aurora_i18n::tr!("common-pay"), ActionKind::Flat, amount.is_some()),
                    button("", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, true),
                ],
                24.0,
            ) {
                Some(0) => pay = amount,
                Some(_) => cancel = true,
                None => {}
            }
        });
        // PayConfirmation, a notification in Firestorm
        if let Some(Payee {
            stage: Stage::Confirm(value),
            ..
        }) = self.payee
        {
            let answer = Modal::new(egui::Id::unique("pay_classic_confirm"))
                .show(ctx, |ui| {
                    crate::ui::widgets::dialog_text(
                        ui,
                        RichText::new(aurora_i18n::tr!("ui-pay-confirm", amount = money(value), name = name.clone())).color(p.ink),
                    );
                    widgets::dialog_buttons(
                        ui,
                        p,
                        &[
                            button("", aurora_i18n::tr!("common-pay"), ActionKind::Primary, true),
                            button("", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, true),
                        ],
                        24.0,
                    )
                })
                .inner;
            match answer {
                Some(0) => give = Some(value),
                Some(_) => {
                    if let Some(payee) = self.payee.as_mut() {
                        payee.stage = Stage::Edit;
                    }
                }
                None => {}
            }
        }
        if let Some(amount) = pay {
            self.pay(amount, world, confirm, threshold, actions);
        }
        if let Some(amount) = give {
            self.give(amount, world, actions);
        }
        // Firestorm closes the window as it gives
        if !open
            || cancel
            || self
                .payee
                .as_ref()
                .is_some_and(|payee| matches!(payee.stage, Stage::Sending { .. }) || pay.is_some_and(|_| payee.stage == Stage::Edit))
        {
            self.leave_payee();
        }
    }

    /// The Aurora look of a payment to an object (floater_pay_object.xml):
    /// its buttons of llSetPayPrice, the free amount unless the script hides
    /// it, the confirmation above the threshold. Returns the amount to pay,
    /// which `Interactions::confirm` checks again.
    pub fn show_object(&mut self, ctx: &egui::Context, p: &Palette, state: &mut Interactions, world: &World, rules: Rules) -> Option<i32> {
        let Rules {
            contactless,
            confirm,
            threshold,
            ..
        } = rules;
        // the window of a payment just made stays a moment: its terminal says
        // the payment is on its way, then accepted once the balance changed,
        // and the window closes by itself (`Interactions::paid`). Without
        // the server's answer it closes without saying so.
        let receipt = !state.dialog.as_ref().is_some_and(|d| d.target.action == Action::Pay);
        if receipt {
            // (a payment the terminal did not make itself, like the demo's
            // scripted one, leaves nothing to show: the window is closed)
            let Some(shown) = self.object_receipt.as_mut().filter(|_| contactless && state.paid.is_some()) else {
                state.paid = None;
                self.object_receipt = None;
                return None;
            };
            let now = ctx.input(|i| i.time);
            let since = *shown.since.get_or_insert(now);
            if shown.answered && shown.accepted.is_none() {
                shown.accepted = Some(now);
            }
            let over = match shown.accepted {
                Some(at) => now - at >= OBJECT_ACCEPTED,
                None => now - since >= OBJECT_ANSWER_WAIT,
            };
            if over {
                state.paid = None;
                self.object_receipt = None;
                self.object_window = None;
                return None;
            }
            ctx.request_repaint_after_secs(0.1);
        } else {
            self.object_receipt = None;
        }
        let accepted = self.object_receipt.as_ref().is_some_and(|shown| shown.accepted.is_some());
        let d = if receipt { state.paid.as_mut() } else { state.dialog.as_mut() }?;
        // the terminal of this window only: a hold never passes from the
        // window of an object to the next one
        let window = (d.target.object, d.opened);
        // nor does an amount waiting for its "Pay": it was asked for the
        // other object
        let confirm_id = egui::Id::unique("pay_object_confirm");
        if self.object_window != Some(window) {
            ctx.data_mut(|data| data.remove::<i32>(confirm_id));
            self.object_window = Some(window);
            self.object_terminal = terminal::Terminal::default();
        }
        let center = ctx.content_rect().center();
        let mut open = true;
        let mut close = false;
        let mut result = None;
        let mut asked: Option<i32> = ctx.data(|data| data.get_temp(confirm_id));
        let available = world.objects.index_of_uuid(&d.target.object).is_some();
        let owner = d.props.as_ref().map(|props| {
            world
                .social
                .avatar_names
                .complete(&props.owner_id)
                .or_else(|| world.avatar_name(&props.owner_id))
                .unwrap_or_else(|| aurora_i18n::tr!("ui-object-actions-loading-name").into())
        });
        let outer = window_width(ctx, WIDTH);
        Floater::new(
            "object_payment",
            aurora_i18n::tr!("common-pay-object"),
            egui::pos2(center.x - outer / 2.0, center.y - 180.0),
            Vec2::new(outer, 300.0),
        )
        .auto_height()
        .show(ctx, p, &mut open, |ui| {
            ui.set_width(WIDTH);
            ui.spacing_mut().item_spacing.y = 10.0;
            card(ui, p, |ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
                ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.raised);
                if let Some(t) = super::icons::global("box") {
                    ui.painter().image(
                        t.id(),
                        egui::Rect::from_center_size(rect.center(), Vec2::splat(20.0)),
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        p.violet_pale,
                    );
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    let name = d.props.as_ref().map_or_else(
                        || aurora_i18n::tr!("ui-object-actions-loading-object-information").to_owned(),
                        |props| props.name.clone(),
                    );
                    ui.add(egui::Label::new(RichText::new(name).size(14.0).strong().color(p.ink)).truncate());
                    if let Some(owner) = &owner {
                        ui.label(
                            RichText::new(aurora_i18n::tr!("ui-pay-owned-by", name = owner.clone()))
                                .size(11.5)
                                .color(p.muted),
                        );
                    }
                });
            });
            if !available {
                ui.label(RichText::new(aurora_i18n::tr!("ui-object-actions-this-object-is-no-longer-available")).color(p.danger));
            }
            let Some((default, buttons)) = d.prices.clone() else {
                let text = if d.opened.elapsed().as_secs() > 15 {
                    aurora_i18n::tr!("ui-object-actions-the-simulator-did-not-respond-close-and-try-again")
                } else {
                    aurora_i18n::tr!("ui-object-actions-loading-suggested-amounts")
                };
                ui.label(RichText::new(text).color(p.muted));
                if widgets::dialog_buttons(
                    ui,
                    p,
                    &[button("", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, true)],
                    BUTTON_H,
                )
                .is_some()
                {
                    close = true;
                }
                return;
            };
            // PAY_PRICE_HIDE (-1) hides the free amount
            let free = default != -1;
            let quick: Vec<i32> = buttons.iter().copied().filter(|v| *v > 0).collect();
            // with the free amount, a button fills it in; without it (a vendor
            // selling at its prices), the button pays at once, like the
            // Legacy Viewer's quick-pay buttons (LLFloaterPay::onGive). With
            // the terminal a vendor's button chooses its price, and the card
            // or the Pay button pays it: the only price is chosen already,
            // and an amount that is none of them (the last one paid
            // elsewhere) is not.
            let chooses = free || contactless;
            let amount_before = d.amount.clone();
            let mut amount = None;
            let mut pay = None;
            // (greyed once the payment is made)
            ui.add_enabled_ui(!receipt, |ui| {
                if free {
                    amount_field(ui, p, &mut d.amount, &mut false);
                } else {
                    ui.label(RichText::new(aurora_i18n::tr!("ui-pay-object-amounts")).size(12.0).color(p.muted));
                }
                if !receipt && contactless && !free && parse_amount(&d.amount).is_none_or(|a| !quick.contains(&a)) {
                    d.amount = match quick.as_slice() {
                        [only] => only.to_string(),
                        _ => String::new(),
                    };
                }
                amount = if chooses { parse_amount(&d.amount) } else { None };
                if !quick.is_empty() {
                    ui.columns(quick.len(), |cols| {
                        for (col, value) in cols.iter_mut().zip(quick.iter().copied()) {
                            let (icon, kind) = if !chooses {
                                ("coin-filled", ActionKind::Primary)
                            } else if amount == Some(value) {
                                ("", ActionKind::Primary)
                            } else {
                                ("", ActionKind::Flat)
                            };
                            let h = if chooses { 28.0 } else { 40.0 };
                            if widgets::action_button(col, p, icon, &money(value), kind, Vec2::new(col.available_width(), h)).clicked() {
                                if chooses {
                                    d.amount = value.to_string();
                                } else if asked.is_none() && available {
                                    pay = Some(value);
                                }
                            }
                        }
                    });
                }
                amount = if chooses { parse_amount(&d.amount) } else { None };
            });
            if d.amount != amount_before {
                asked = None;
                self.object_terminal.stop();
            }
            let after = amount.zip(world.balance).map(|(a, b)| b - a).filter(|_| !receipt);
            ui.horizontal(|ui| {
                ui.label(RichText::new(aurora_i18n::tr!("ui-pay-balance")).size(12.0).color(p.muted));
                ui.label(
                    RichText::new(world.balance.map_or_else(|| "…".to_owned(), money))
                        .size(12.0)
                        .strong()
                        .color(p.ink),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(after) = after.filter(|a| *a >= 0) {
                        ui.label(RichText::new(money(after)).size(12.0).strong().color(p.ink));
                        ui.label(RichText::new(aurora_i18n::tr!("ui-pay-after")).size(12.0).color(p.muted));
                    }
                });
            });
            // a notice only: the payment stays possible and opens Buy L$ for
            // what is missing (give_money, can_afford_transaction)
            let short = if free || amount.is_some() {
                after.is_some_and(|a| a < 0)
            } else {
                world.balance.zip(quick.iter().min()).is_some_and(|(b, low)| *low > b)
            };
            if short {
                band(ui, p.danger, |ui| {
                    ui.label(RichText::new(aurora_i18n::tr!("common-insufficient-or-unknown-balance")).color(p.danger));
                });
            }
            if let Some(error) = d.error.as_ref().filter(|_| !receipt) {
                ui.label(RichText::new(error).color(p.danger));
            }
            if let Some(value) = asked {
                band(ui, p.amber, |ui| {
                    let name = d.props.as_ref().map(|props| props.name.clone()).unwrap_or_default();
                    ui.label(
                        RichText::new(aurora_i18n::tr!("ui-pay-confirm", amount = money(value), name = name))
                            .strong()
                            .color(p.amber),
                    );
                });
                match widgets::dialog_buttons(
                    ui,
                    p,
                    &[
                        button("", aurora_i18n::tr!("common-no"), ActionKind::Flat, true),
                        button("coin-filled", aurora_i18n::tr!("common-pay"), ActionKind::Primary, true),
                    ],
                    BUTTON_H,
                ) {
                    Some(0) => asked = None,
                    Some(_) => {
                        result = Some(value);
                        asked = None;
                    }
                    None => {}
                }
                return;
            }
            let label = amount.map_or_else(
                || aurora_i18n::tr!("common-pay").to_owned(),
                |a| aurora_i18n::tr!("ui-pay-amount", amount = money(a)).to_owned(),
            );
            if contactless {
                // the terminal in the Pay button's place, and a Pay button
                // that holds the card in our place; short of L$ the payment
                // stays possible and opens Buy L$, as above
                let holder = world.social.display_name_of(&world.agent_id);
                let received = if accepted {
                    let name = d.props.as_ref().map(|props| props.name.clone()).unwrap_or_default();
                    aurora_i18n::tr!("ui-pay-terminal-accepted-help", name = name, amount = money(amount.unwrap_or(0)))
                } else {
                    String::new()
                };
                let status = if accepted {
                    terminal::Status::Accepted(&received)
                } else if receipt {
                    terminal::Status::Sending
                } else if !available {
                    terminal::Status::Blocked {
                        label: aurora_i18n::tr!("ui-pay-terminal-ready"),
                        text: aurora_i18n::tr!("ui-object-actions-this-object-is-no-longer-available"),
                        alert: true,
                    }
                } else if amount.is_none() {
                    terminal::Status::Blocked {
                        label: aurora_i18n::tr!("ui-pay-terminal-amount"),
                        text: if free {
                            aurora_i18n::tr!("ui-pay-terminal-amount-help")
                        } else {
                            aurora_i18n::tr!("ui-pay-terminal-price-help")
                        },
                        alert: false,
                    }
                } else {
                    terminal::Status::Ready
                };
                let view = terminal::View {
                    amount,
                    holder: &holder,
                    status,
                    reduce_motion: rules.reduce_motion,
                    frozen: None,
                };
                if self.object_terminal.show(ui, p, &view) {
                    pay = amount;
                }
                let playing = self.object_terminal.playing();
                let can_pay = available && amount.is_some() && !playing;
                if receipt {
                    // nothing left to cancel: the window closes by itself
                    let leave = [button("", aurora_i18n::tr!("common-close"), ActionKind::Flat, true)];
                    if widgets::dialog_buttons(ui, p, &leave, BUTTON_H).is_some() {
                        close = true;
                    }
                } else {
                    match widgets::dialog_buttons(
                        ui,
                        p,
                        &[
                            button("", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, true),
                            button("coin-filled", &label, ActionKind::Primary, can_pay),
                        ],
                        BUTTON_H,
                    ) {
                        Some(0) if playing => self.object_terminal.stop(),
                        Some(0) => close = true,
                        Some(_) => self.object_terminal.play(),
                        None => {}
                    }
                }
            } else {
                // without the free amount the Legacy Viewer hides its Pay
                // button: the prices above pay
                let mut buttons = vec![button("", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, true)];
                if free {
                    buttons.push(button("coin-filled", &label, ActionKind::Primary, available && amount.is_some()));
                }
                match widgets::dialog_buttons(ui, p, &buttons, BUTTON_H) {
                    Some(0) => close = true,
                    Some(_) => pay = amount,
                    None => {}
                }
            }
            if let Some(a) = pay {
                if needs_confirmation(confirm, threshold, a, world.balance, false) {
                    asked = Some(a);
                } else {
                    result = Some(a);
                }
            }
        });
        ctx.data_mut(|data| match asked {
            Some(a) => {
                data.insert_temp(confirm_id, a);
            }
            None => {
                data.remove::<i32>(confirm_id);
            }
        });
        if !open || close {
            widgets::closed_by_user(ctx, "object_payment");
            state.dialog = None;
            state.paid = None;
            self.object_window = None;
            self.object_receipt = None;
            ctx.data_mut(|data| {
                data.remove::<i32>(confirm_id);
            });
            return None;
        }
        // the payment leaves: if `Interactions::confirm` sends it, the window
        // stays to say what became of it
        if let Some(amount) = result.filter(|_| contactless) {
            self.object_receipt = Some(Receipt {
                amount,
                ..Receipt::default()
            });
        }
        result
    }

    /// PayConfirmation of a payment to an object in Firestorm's look: the
    /// answer once given.
    pub fn show_object_confirm(&mut self, ctx: &egui::Context, p: &Palette) -> Option<i32> {
        let (amount, name) = self.object_confirm.clone()?;
        let answer = Modal::new(egui::Id::unique("pay_object_confirm_classic"))
            .show(ctx, |ui| {
                crate::ui::widgets::dialog_text(
                    ui,
                    RichText::new(aurora_i18n::tr!("ui-pay-confirm", amount = money(amount), name = name)).color(p.ink),
                );
                widgets::dialog_buttons(
                    ui,
                    p,
                    &[
                        button("", aurora_i18n::tr!("common-pay"), ActionKind::Primary, true),
                        button("", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, true),
                    ],
                    24.0,
                )
            })
            .inner;
        match answer {
            Some(0) => {
                self.object_confirm = None;
                Some(amount)
            }
            Some(_) => {
                self.object_confirm = None;
                None
            }
            None => None,
        }
    }

    /// AURORA_DEMO_PAY: the window in the state its mode names
    /// (docs/TESTING.md).
    pub fn demo(&mut self, id: Uuid, mode: &str) {
        let group = mode == "group";
        self.open(id, group);
        // the terminal (most of the way through a hold, or live), the Pay
        // button alone, or the Legacy look
        self.demo_hold = (mode == "hold").then_some(0.9);
        self.demo_terminal = matches!(mode, "terminal" | "hold");
        self.demo_button = mode == "button";
        self.demo_classic = mode == "classic";
        if let Some(payee) = self.payee.as_mut() {
            match mode {
                "short" => payee.amount = "1500".into(),
                "empty" => payee.amount.clear(),
                "confirm" => {
                    payee.amount = "500".into();
                    payee.stage = Stage::Confirm(500);
                }
                "sent" => {
                    payee.amount = "25".into();
                    payee.message = aurora_i18n::tr!("demo-pay-message").into();
                    payee.stage = Stage::Sent {
                        amount: 25,
                        balance: Some(975),
                    };
                }
                _ => payee.amount = "25".into(),
            }
        }
    }
}

fn button<'a>(icon: &'a str, label: &'a str, kind: ActionKind, enabled: bool) -> DialogButton<'a> {
    DialogButton {
        icon,
        label,
        kind,
        enabled,
    }
}

/// Cut `text` to `max` bytes on a character boundary (max_length_bytes).
fn truncate_bytes(text: &mut String, max: usize) {
    if text.len() > max {
        let mut end = max;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
}

/// A raised card of the window, its content in a row.
fn card(ui: &mut egui::Ui, p: &Palette, body: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(p.field)
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(egui::Margin::symmetric(10, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                body(ui);
            });
        });
}

/// A band of `color` with its edge mark: a confirmation or a refusal.
fn band(ui: &mut egui::Ui, color: egui::Color32, body: impl FnOnce(&mut egui::Ui)) {
    let response = egui::Frame::new()
        .fill(color.gamma_multiply(0.10))
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(egui::Margin {
            left: 12,
            right: 10,
            top: 8,
            bottom: 8,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| body(ui));
        })
        .response;
    let r = response.rect;
    ui.painter().rect_filled(
        egui::Rect::from_min_max(r.left_top(), egui::pos2(r.left() + 3.0, r.bottom())),
        egui::CornerRadius::ZERO,
        color,
    );
}

/// The amount in large figures, ready to type into (digits only).
///
/// True when Enter was pressed in the field itself: the only Enter that pays
/// (#5678). The Second Life viewer's default button (`setDefaultBtn("pay
/// btn")` in LLFloaterPay::postBuild, clicked by LLPanel::handleKeyHere)
/// only hears Enter while the Pay floater holds the keyboard focus; egui's
/// input is the whole viewer's, so an Enter
/// typed in local chat, an IM or the payment message paid the amount filled
/// in. Only the amount field answers it here, stricter than the Second Life
/// viewer, whose message line also reaches its default button: the message
/// is written last and an Enter that ends it must not pay.
fn amount_field(ui: &mut egui::Ui, p: &Palette, text: &mut String, focus: &mut bool) -> bool {
    let mut enter = false;
    egui::Frame::new()
        .fill(p.bar)
        .corner_radius(ui.visuals().window_corner_radius)
        .stroke(egui::Stroke::new(1.0, p.violet_light.gamma_multiply(0.45)))
        .inner_margin(egui::Margin::symmetric(10, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // "L$" on the figures' baseline
            let row = Vec2::new(ui.available_width(), 40.0);
            ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Max), |ui| {
                let font = egui::FontId::proportional(32.0);
                let digits_w = ui
                    .painter()
                    .layout_no_wrap(if text.is_empty() { "0".into() } else { text.clone() }, font.clone(), p.ink)
                    .size()
                    .x
                    + 8.0;
                let cur_w = 26.0;
                ui.add_space(((ui.available_width() - digits_w - cur_w) / 2.0).max(0.0));
                ui.label(RichText::new(aurora_i18n::currency()).size(18.0).strong().color(p.muted));
                // the hint in the figures' font: egui lays a hint out in the
                // body text style, not in the field's `font` (a small "0"
                // above the baseline of "L$")
                // the focus as this frame's input reaches the field, before it
                // is drawn: a widget drawn earlier (the chat bar) that took
                // the focus with a click of this frame took the Enter with it
                let field_id = ui.scope_id().with("pay amount");
                let had_focus = ui.memory(|m| m.has_focus(field_id));
                let response = widgets::restricted_text_field(ui, true, text, widgets::TextPolicy::Digits, |b, _| {
                    egui::TextEdit::singleline(b)
                        .id(field_id)
                        .font(font.clone())
                        .text_color(p.ink)
                        .hint_text(RichText::new("0").font(font).color(p.muted_dim))
                        .frame(egui::Frame::NONE)
                        .char_limit(AMOUNT_DIGITS)
                        .desired_width(digits_w)
                });
                if std::mem::take(focus) {
                    response.request_focus();
                }
                // a single-line field gives its focus up on Enter. Not
                // `lost_focus()`: it stays true for two frames after the
                // focus left, and an Enter typed elsewhere in them would pay
                enter = had_focus && !response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            });
        });
    enter
}

/// "L$ 25 sent to Nova", the new balance and the message sent.
fn sent(ui: &mut egui::Ui, p: &Palette, name: &str, amount: i32, balance: Option<i32>, message: &str) {
    ui.vertical_centered(|ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.add_space(10.0);
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(46.0), Sense::hover());
        ui.painter().circle_filled(rect.center(), 23.0, p.success.gamma_multiply(0.15));
        if let Some(t) = super::icons::global("check") {
            ui.painter().image(
                t.id(),
                egui::Rect::from_center_size(rect.center(), Vec2::splat(26.0)),
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                p.success,
            );
        }
        ui.label(
            RichText::new(aurora_i18n::tr!("ui-pay-sent", amount = money(amount), name = name.to_owned()))
                .size(15.0)
                .strong()
                .color(p.ink),
        );
        let mut detail = balance.map_or_else(String::new, |b| {
            aurora_i18n::tr!("ui-pay-new-balance", amount = money(b)).to_owned()
        });
        if !message.trim().is_empty() {
            if !detail.is_empty() {
                detail.push_str(" · ");
            }
            detail.push_str(&format!("« {} »", message.trim()));
        }
        if !detail.is_empty() {
            ui.label(RichText::new(detail).size(12.0).color(p.muted));
        }
        ui.add_space(4.0);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use widgets::elide_tests::Frames;

    /// The Aurora look with its terminal or its Pay button alone, and no
    /// confirmation.
    fn rules(contactless: bool) -> Rules {
        Rules {
            classic: false,
            contactless,
            confirm: false,
            threshold: 200,
            reduce_motion: false,
        }
    }

    /// A click on the text `label` of the window `draw` shows.
    fn click(frames: &mut Frames, mut draw: impl FnMut(&mut egui::Ui), label: &str) {
        let texts = frames.run(Vec::new(), &mut draw);
        let pos = texts
            .iter()
            .find(|t| t.source == label)
            .unwrap_or_else(|| panic!("no {label} in the window"))
            .rect
            .center();
        for pressed in [true, false] {
            frames.run(
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
                &mut draw,
            );
        }
    }

    /// One frame of the window `draw` shows; true when it says `text`.
    fn shows(frames: &mut Frames, draw: impl FnMut(&mut egui::Ui), text: &str) -> bool {
        frames.run(Vec::new(), draw).iter().any(|t| t.source == text)
    }

    /// With the terminal a vendor's only price is chosen already and a click
    /// on it pays nothing; the Pay button holds the card to the end of the
    /// hold, then the payment leaves, the window says it was accepted once
    /// the balance changed and closes by itself; Cancel on the way takes the
    /// card back: nothing leaves and the window stays.
    #[test]
    fn the_terminal_pays_a_vendor_after_its_hold_and_cancel_takes_the_card_back() {
        let library = std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load());
        for stop in [false, true] {
            let mut world = World::new(library.clone());
            for event in crate::demo::events().into_iter().chain(crate::demo::action_events()) {
                world.apply(event);
            }
            world.balance = Some(1000);
            let idx = world.objects.index_of_uuid(&crate::demo::action_id(972)).unwrap();
            let target = crate::interaction::menu_target(&world, idx, Action::Pay).unwrap();
            let mut state = Interactions::default();
            state.open_unchecked(target);
            state.on_properties(&[aurora_net::build::ObjectProps {
                object_id: target.root,
                name: "Vendor".into(),
                ..Default::default()
            }]);
            state.on_prices(target.object, -1, vec![180, -1, -1, -1]);
            let mut frames = Frames::new();
            let theme = crate::theme::Theme::default();
            theme.apply(&frames.ctx, 1.0);
            let p = theme.palette();
            let mut pay = PayUi::default();
            let commands = std::cell::RefCell::new(Vec::new());
            let open = std::cell::Cell::new(true);
            let receipt = std::cell::Cell::new(false);
            let accepted = aurora_i18n::tr!("ui-pay-terminal-accepted");
            let mut said = false;
            let mut draw = |ui: &mut egui::Ui| {
                if let Some(amount) = pay.show_object(ui.ctx(), &p, &mut state, &world, rules(true))
                    && let Some(command) = state.confirm(&world, Some(amount))
                {
                    pay.object_sent(&command, &state, &world);
                    commands.borrow_mut().push(command);
                    // the server's answer, as the demo gives it
                    pay.on_balance(820);
                }
                open.set(state.dialog.is_some());
                receipt.set(state.paid.is_some());
            };
            for _ in 0..3 {
                frames.run(Vec::new(), &mut draw);
            }
            click(&mut frames, &mut draw, &money(180));
            for _ in 0..90 {
                frames.run(Vec::new(), &mut draw);
            }
            assert!(commands.borrow().is_empty(), "a click on the price pays nothing");
            click(&mut frames, &mut draw, &aurora_i18n::tr!("ui-pay-amount", amount = money(180)));
            for _ in 0..30 {
                frames.run(Vec::new(), &mut draw);
            }
            assert!(commands.borrow().is_empty(), "nothing before the end of the hold");
            if stop {
                click(&mut frames, &mut draw, aurora_i18n::tr!("common-cancel"));
            }
            for _ in 0..90 {
                said |= shows(&mut frames, &mut draw, accepted);
            }
            if stop {
                assert!(commands.borrow().is_empty(), "the card taken back");
                assert!(open.get(), "Cancel on the way keeps the window");
                assert!(!receipt.get() && !said);
            } else {
                assert!(
                    matches!(commands.borrow().as_slice(), [NetCommand::PayObject { amount: 180, .. }]),
                    "{:?}",
                    commands.borrow()
                );
                assert!(!open.get(), "nothing left to pay in the window");
                assert!(receipt.get() && said, "the window stays to say the payment was accepted");
                // then closes by itself, with no second payment
                for _ in 0..120 {
                    frames.run(Vec::new(), &mut draw);
                }
                assert!(!receipt.get(), "the window closed by itself");
                assert_eq!(commands.borrow().len(), 1);
                // a payment the terminal did not make (the demo's scripted
                // one) shows nothing: its window is closed at once
                state.open_unchecked(target);
                state.on_properties(&[aurora_net::build::ObjectProps {
                    object_id: target.root,
                    name: "Vendor".into(),
                    ..Default::default()
                }]);
                state.on_prices(target.object, -1, vec![180, -1, -1, -1]);
                assert!(state.confirm(&world, Some(180)).is_some());
                assert!(state.paid.is_some());
                frames.run(Vec::new(), |ui| {
                    assert!(pay.show_object(ui.ctx(), &p, &mut state, &world, rules(true)).is_none());
                });
                assert!(state.paid.is_none());
            }
        }
    }

    /// The resident's window with the terminal: its Pay button sends the
    /// payment at the end of the hold, not at the click.
    #[test]
    fn the_terminal_pays_a_resident_at_the_end_of_the_hold() {
        let to = Uuid::from_u128(1);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.apply(NetEvent::Balance(100));
        let mut frames = Frames::new();
        let theme = crate::theme::Theme::default();
        theme.apply(&frames.ctx, 1.0);
        let p = theme.palette();
        let (avatars, images) = (HashMap::new(), HashMap::new());
        let mut pay = PayUi::default();
        pay.open(to, false);
        pay.payee.as_mut().unwrap().amount = "25".into();
        let sent = std::cell::RefCell::new(Vec::new());
        let sending = std::cell::Cell::new(false);
        let mut draw = |ui: &mut egui::Ui| {
            for action in pay.show(ui.ctx(), &p, &world, (&avatars, &images), rules(true)) {
                sent.borrow_mut().push(action);
            }
            sending.set(pay.payee.as_ref().is_some_and(|payee| matches!(payee.stage, Stage::Sending { .. })));
        };
        for _ in 0..3 {
            frames.run(Vec::new(), &mut draw);
        }
        click(&mut frames, &mut draw, &aurora_i18n::tr!("ui-pay-amount", amount = money(25)));
        for _ in 0..30 {
            frames.run(Vec::new(), &mut draw);
        }
        assert!(sent.borrow().is_empty() && !sending.get(), "nothing before the end of the hold");
        for _ in 0..60 {
            frames.run(Vec::new(), &mut draw);
        }
        assert!(
            matches!(
                sent.borrow().as_slice(),
                [PayAction::Send(cmd)] if matches!(**cmd, NetCommand::PayResident { amount: 25, group: false, .. })
            ),
            "{:?}",
            sent.borrow()
        );
        assert!(sending.get(), "the window waits for the server's answer");
    }

    #[test]
    fn both_object_pay_windows_send_menu_payments_and_close() {
        let library = std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load());
        for classic in [false, true] {
            for linked in [false, true] {
                let mut world = World::new(library.clone());
                for event in crate::demo::events().into_iter().chain(crate::demo::action_events()) {
                    world.apply(event);
                }
                let parent = world.objects.index_of_uuid(&crate::demo::action_id(972)).unwrap();
                world.objects.get_mut(parent).unwrap().click_action = crate::interaction::code::TOUCH;
                let idx = if linked {
                    let child = world.objects.index_of_uuid(&crate::demo::action_id(974)).unwrap();
                    world.objects.get_mut(child).unwrap().parent_id = 972;
                    child
                } else {
                    parent
                };
                let target = crate::interaction::menu_target(&world, idx, Action::Pay).unwrap();
                let mut state = Interactions::default();
                state.open_unchecked(target);
                state.on_properties(&[aurora_net::build::ObjectProps {
                    object_id: target.root,
                    name: "Tip jar".into(),
                    ..Default::default()
                }]);
                state.on_prices(target.object, 10, vec![1, 5, 10, 20]);
                let mut frames = widgets::elide_tests::Frames::new();
                let theme = crate::theme::Theme::default();
                theme.apply(&frames.ctx, 1.0);
                let p = theme.palette();
                let mut pay = PayUi::default();
                let mut commands = Vec::new();
                {
                    let mut draw = |ui: &mut egui::Ui| {
                        let answer = if classic {
                            super::super::object_actions::show(ui.ctx(), &p, &mut state, &world)
                        } else {
                            pay.show_object(ui.ctx(), &p, &mut state, &world, rules(false)).map(Some)
                        };
                        if let Some(amount) = answer
                            && let Some(command) = state.confirm(&world, amount)
                        {
                            commands.push(command);
                        }
                    };
                    let label = if classic {
                        aurora_i18n::tr!("common-pay").to_owned()
                    } else {
                        aurora_i18n::tr!("ui-pay-amount", amount = money(10)).to_owned()
                    };
                    for _ in 0..3 {
                        frames.run(Vec::new(), &mut draw);
                    }
                    let texts = frames.run(Vec::new(), &mut draw);
                    let pos = texts.iter().find(|t| t.source == label).expect("Pay button").rect.center();
                    for pressed in [true, false] {
                        frames.run(
                            vec![
                                egui::Event::PointerMoved(pos),
                                egui::Event::PointerButton {
                                    pos,
                                    button: egui::PointerButton::Primary,
                                    pressed,
                                    modifiers: Default::default(),
                                },
                            ],
                            &mut draw,
                        );
                    }
                    frames.run(Vec::new(), &mut draw);
                }
                assert!(matches!(commands.as_slice(), [NetCommand::PayObject { object, amount: 10, .. }] if *object == target.clicked_id));
                assert!(state.dialog.is_none(), "classic={classic}, linked={linked}");
            }
        }
    }

    /// An amount waiting for "Pay" belongs to the window it was asked in: the
    /// window of the next object starts without a question.
    #[test]
    fn a_payment_question_never_passes_to_the_next_object() {
        let library = std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load());
        let mut world = World::new(library);
        for event in crate::demo::events().into_iter().chain(crate::demo::action_events()) {
            world.apply(event);
        }
        // a prim of the vendor, payable like it
        let child = world.objects.index_of_uuid(&crate::demo::action_id(974)).unwrap();
        world.objects.get_mut(child).unwrap().parent_id = 972;
        let target = |id| {
            let idx = world.objects.index_of_uuid(&crate::demo::action_id(id)).unwrap();
            crate::interaction::menu_target(&world, idx, Action::Pay).unwrap()
        };
        let (first, second) = (target(972), target(974));
        assert_ne!(first.object, second.object);
        let mut state = Interactions::default();
        let mut frames = widgets::elide_tests::Frames::new();
        let theme = crate::theme::Theme::default();
        theme.apply(&frames.ctx, 1.0);
        let p = theme.palette();
        let mut pay = PayUi::default();
        let confirm = egui::Id::unique("pay_object_confirm");
        let asked = |ctx: &egui::Context| ctx.data(|data| data.get_temp::<i32>(confirm));
        state.open_unchecked(first);
        let mut draw = |frames: &mut widgets::elide_tests::Frames, state: &mut Interactions| {
            for _ in 0..3 {
                frames.run(Vec::new(), |ui: &mut egui::Ui| {
                    assert!(pay.show_object(ui.ctx(), &p, state, &world, rules(false)).is_none());
                });
            }
        };
        draw(&mut frames, &mut state);
        frames.ctx.data_mut(|data| data.insert_temp(confirm, 500));
        draw(&mut frames, &mut state);
        assert_eq!(asked(&frames.ctx), Some(500), "the question waits in its own window");
        state.open_unchecked(second);
        draw(&mut frames, &mut state);
        assert_eq!(asked(&frames.ctx), None);
    }

    /// Issue #1869: a vendor hiding the free amount (llSetPayPrice(PAY_HIDE,
    /// [180, …])) sells at one click on its price, in both windows, like
    /// the Legacy Viewer's quick-pay buttons; short of L$, the same click
    /// asks for Buy L$ instead of a greyed button.
    #[test]
    fn a_vendor_price_pays_at_one_click_or_asks_for_the_missing_l() {
        let library = std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load());
        for classic in [false, true] {
            for (balance, last) in [(Some(1000), 0), (Some(1000), 25), (Some(100), 0), (None, 0)] {
                let mut world = World::new(library.clone());
                for event in crate::demo::events().into_iter().chain(crate::demo::action_events()) {
                    world.apply(event);
                }
                world.balance = balance;
                let idx = world.objects.index_of_uuid(&crate::demo::action_id(972)).unwrap();
                let target = crate::interaction::menu_target(&world, idx, Action::Pay).unwrap();
                let mut state = Interactions::default();
                if last > 0 {
                    // an earlier payment at another price (`last_amount`)
                    state.open_unchecked(target);
                    state.on_properties(&[aurora_net::build::ObjectProps {
                        object_id: target.root,
                        ..Default::default()
                    }]);
                    state.on_prices(target.object, 10, vec![last]);
                    let mut rich = World::new(library.clone());
                    for event in crate::demo::events().into_iter().chain(crate::demo::action_events()) {
                        rich.apply(event);
                    }
                    rich.balance = Some(1000);
                    assert!(state.confirm(&rich, Some(last)).is_some());
                }
                state.open_unchecked(target);
                state.on_properties(&[aurora_net::build::ObjectProps {
                    object_id: target.root,
                    name: "Vendor".into(),
                    ..Default::default()
                }]);
                state.on_prices(target.object, -1, vec![180, -1, -1, -1]);
                let mut frames = widgets::elide_tests::Frames::new();
                let theme = crate::theme::Theme::default();
                theme.apply(&frames.ctx, 1.0);
                let p = theme.palette();
                let mut pay = PayUi::default();
                let mut commands = Vec::new();
                let mut shortfall = None;
                {
                    let mut draw = |ui: &mut egui::Ui| {
                        let answer = if classic {
                            super::super::object_actions::show(ui.ctx(), &p, &mut state, &world)
                        } else {
                            pay.show_object(ui.ctx(), &p, &mut state, &world, rules(false)).map(Some)
                        };
                        if let Some(amount) = answer {
                            match state.confirm(&world, amount) {
                                Some(command) => commands.push(command),
                                None => shortfall = state.take_shortfall(),
                            }
                        }
                    };
                    for _ in 0..3 {
                        frames.run(Vec::new(), &mut draw);
                    }
                    let texts = frames.run(Vec::new(), &mut draw);
                    let pos = texts.iter().find(|t| t.source == money(180)).expect("price button").rect.center();
                    for pressed in [true, false] {
                        frames.run(
                            vec![
                                egui::Event::PointerMoved(pos),
                                egui::Event::PointerButton {
                                    pos,
                                    button: egui::PointerButton::Primary,
                                    pressed,
                                    modifiers: Default::default(),
                                },
                            ],
                            &mut draw,
                        );
                    }
                    frames.run(Vec::new(), &mut draw);
                }
                let case = format!("classic={classic}, balance={balance:?}, last={last}");
                match balance {
                    Some(1000) => {
                        assert!(
                            matches!(commands.as_slice(), [NetCommand::PayObject { object, amount: 180, .. }] if *object == target.clicked_id),
                            "{case}: {commands:?}"
                        );
                        assert!(state.dialog.is_none(), "{case}");
                    }
                    _ => {
                        assert!(commands.is_empty(), "{case}");
                        assert_eq!(shortfall, Some(180 - balance.unwrap_or(0)), "{case}");
                        assert!(state.dialog.is_some(), "{case}: the window stays to try again");
                    }
                }
            }
        }
    }

    /// Issue #5678: Enter pays only from the amount field. An Enter typed in
    /// another window (local chat, an IM), at the end of the payment
    /// message, or with nothing focused pays nothing, with the terminal and
    /// with the plain Pay button.
    #[test]
    fn only_enter_in_the_amount_field_pays() {
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Where {
            Amount,
            Message,
            Chat,
            /// a click on the chat bar and the Enter in one input batch
            /// (a hitch), the chat bar drawn before the Pay window
            ChatAtOnce,
            Nowhere,
        }
        let enter = || egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let library = std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load());
        for contactless in [false, true] {
            for place in [Where::Amount, Where::Message, Where::Chat, Where::ChatAtOnce, Where::Nowhere] {
                let mut world = World::new(library.clone());
                world.apply(NetEvent::Balance(5000));
                let mut frames = Frames::new();
                let theme = crate::theme::Theme::default();
                theme.apply(&frames.ctx, 1.0);
                let p = theme.palette();
                let (avatars, images) = (HashMap::new(), HashMap::new());
                // the last amount paid, filled in again as in the report
                let mut pay = PayUi {
                    last_amount: 1100,
                    ..Default::default()
                };
                pay.open(Uuid::from_u128(1), false);
                let mut chat = String::new();
                let sent = std::cell::RefCell::new(Vec::new());
                let mut draw = |ui: &mut egui::Ui| {
                    // another window's text field, like the chat bar
                    egui::Area::new(egui::Id::unique("chat bar"))
                        .fixed_pos(egui::pos2(20.0, 860.0))
                        .show(ui.ctx(), |ui| {
                            ui.add(egui::TextEdit::singleline(&mut chat).hint_text("Chat here"));
                        });
                    for action in pay.show(ui.ctx(), &p, &world, (&avatars, &images), rules(contactless)) {
                        sent.borrow_mut().push(action);
                    }
                };
                // the window opens with the keyboard in the amount field
                for _ in 0..3 {
                    frames.run(Vec::new(), &mut draw);
                }
                match place {
                    Where::Amount => {}
                    Where::Message => click(&mut frames, &mut draw, aurora_i18n::tr!("ui-pay-message-hint")),
                    Where::Chat => click(&mut frames, &mut draw, "Chat here"),
                    Where::ChatAtOnce => {}
                    Where::Nowhere => {
                        if let Some(id) = frames.ctx.memory(|m| m.focused()) {
                            frames.ctx.memory_mut(|m| m.surrender_focus(id));
                        }
                    }
                }
                if matches!(place, Where::Message | Where::Chat) {
                    frames.run(vec![egui::Event::Text("Thanks!".into())], &mut draw);
                }
                if place == Where::ChatAtOnce {
                    let texts = frames.run(Vec::new(), &mut draw);
                    let pos = texts.iter().find(|t| t.source == "Chat here").expect("the chat bar").rect.center();
                    let button = |pressed| egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    };
                    frames.run(
                        vec![egui::Event::PointerMoved(pos), button(true), button(false), enter()],
                        &mut draw,
                    );
                } else {
                    frames.run(vec![enter()], &mut draw);
                }
                // past the end of the terminal's hold
                for _ in 0..120 {
                    frames.run(Vec::new(), &mut draw);
                }
                let sent = sent.borrow();
                if place == Where::Amount {
                    assert!(
                        matches!(
                            sent.as_slice(),
                            [PayAction::Send(cmd)] if matches!(**cmd, NetCommand::PayResident { amount: 1100, .. })
                        ),
                        "contactless {contactless}: Enter in the amount field pays, {sent:?}"
                    );
                } else {
                    assert!(sent.is_empty(), "contactless {contactless}, {place:?}: {sent:?}");
                }
                match place {
                    Where::Message => assert_eq!(pay.payee.as_ref().unwrap().message, "Thanks!"),
                    Where::Chat => assert_eq!(chat, "Thanks!"),
                    _ => {}
                }
            }
        }
    }

    #[test]
    fn a_payment_is_confirmed_above_the_threshold_only() {
        // LLFloaterPay::onGive with FSConfirmPayments and its threshold
        assert!(!needs_confirmation(true, 200, 200, Some(1000), false));
        assert!(needs_confirmation(true, 200, 201, Some(1000), false));
        assert!(!needs_confirmation(false, 200, 500, Some(1000), false));
        // not when the balance falls short: give_money opens Buy L$ instead
        assert!(!needs_confirmation(true, 200, 500, Some(100), false));
        // nor when paying oneself (FIRE-24208)
        assert!(!needs_confirmation(true, 200, 500, Some(1000), true));
    }

    #[test]
    fn rlva_pay_closes_an_unsent_payment_and_leaves_a_sent_one() {
        let recipient = Uuid::from_u128(3);
        for (stage, closes) in [
            (Stage::Edit, true),
            (Stage::Confirm(25), true),
            (
                Stage::Sending {
                    amount: 25,
                    since: Instant::now(),
                },
                false,
            ),
            (
                Stage::Sent {
                    amount: 25,
                    balance: Some(75),
                },
                false,
            ),
            (Stage::Failed("refused".into()), false),
        ] {
            let mut pay = PayUi::default();
            pay.open(recipient, false);
            pay.payee.as_mut().unwrap().stage = stage.clone();
            assert_eq!(pay.close_resident(), closes, "{stage:?}");
            assert_eq!(pay.payee.is_none(), closes, "{stage:?}");
        }
        assert!(!PayUi::default().close_resident(), "nothing open, no notice");
    }

    #[test]
    fn rlva_pay_restriction_refuses_residents_and_groups_without_a_sent_state() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.rlva_configure(true);
        let restriction = aurora_net::ChatMessage {
            from_name: "RLVa test object".into(),
            source_id: Uuid::from_u128(1),
            owner_id: Uuid::from_u128(2),
            source_type: aurora_net::ChatSourceType::Object,
            chat_type: aurora_net::ChatType::OwnerSay,
            position: glam::Vec3::ZERO,
            message: "@pay=n".into(),
            region: None,
        };
        assert!(world.rlva.receive(&restriction));
        assert!(!world.rlva_can_pay());
        // enough L$: without the check the payment would go out (and not
        // open Buy L$ instead)
        world.balance = Some(100);
        for group in [false, true] {
            let mut pay = PayUi::default();
            let recipient = Uuid::from_u128(if group { 4 } else { 3 });
            pay.open(recipient, group);
            let mut actions = Vec::new();
            pay.give(25, &world, &mut actions);
            assert!(actions.is_empty());
            pay.on_transaction(true, TRANS_GIFT, true, recipient, 25, "");
            pay.on_balance(75);
            assert_eq!(
                pay.payee.as_ref().unwrap().stage,
                Stage::Failed(aurora_i18n::tr!("rlva-blocked").into())
            );
        }
    }

    #[test]
    fn rlva_pay_restriction_does_not_open_a_resident_or_group_payment() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.rlva_configure(true);
        let restriction = aurora_net::ChatMessage {
            from_name: "RLVa test object".into(),
            source_id: Uuid::from_u128(1),
            owner_id: Uuid::from_u128(2),
            source_type: aurora_net::ChatSourceType::Object,
            chat_type: aurora_net::ChatType::OwnerSay,
            position: glam::Vec3::ZERO,
            message: "@pay=n".into(),
            region: None,
        };
        assert!(world.rlva.receive(&restriction));
        for group in [false, true] {
            let mut pay = PayUi::default();
            assert!(!pay.open_if_allowed(Uuid::from_u128(3), group, &world));
            assert!(pay.payee.is_none());
        }
    }

    #[test]
    fn the_last_amount_is_filled_in_again() {
        let mut pay = PayUi::default();
        pay.open(Uuid::from_u128(1), false);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.apply(NetEvent::Balance(100));
        assert_eq!(pay.payee.as_ref().unwrap().amount, "");
        let mut actions = Vec::new();
        pay.give(25, &world, &mut actions);
        assert!(matches!(
            actions.as_slice(),
            [PayAction::Send(cmd)] if matches!(**cmd, NetCommand::PayResident { amount: 25, group: false, .. })
        ));
        pay.open(Uuid::from_u128(2), false);
        assert_eq!(pay.payee.as_ref().unwrap().amount, "25");
    }

    #[test]
    fn a_short_balance_opens_buy_currency_for_what_is_missing() {
        let mut pay = PayUi::default();
        pay.open(Uuid::from_u128(1), false);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.apply(NetEvent::Balance(1000));
        let mut actions = Vec::new();
        pay.give(1500, &world, &mut actions);
        assert!(matches!(actions.as_slice(), [PayAction::BuyCurrency(500)]));
        assert_eq!(pay.payee.as_ref().unwrap().stage, Stage::Edit);
    }

    #[test]
    fn the_server_answer_ends_the_payment() {
        let to = Uuid::from_u128(1);
        let mut pay = PayUi::default();
        pay.open(to, false);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.apply(NetEvent::Balance(100));
        pay.give(25, &world, &mut Vec::new());
        // another transaction does not count
        pay.on_transaction(true, TRANS_GIFT, true, Uuid::from_u128(9), 25, "");
        assert!(matches!(pay.payee.as_ref().unwrap().stage, Stage::Sending { .. }));
        pay.on_transaction(true, TRANS_GIFT, true, to, 25, "");
        pay.on_balance(75);
        assert_eq!(
            pay.payee.as_ref().unwrap().stage,
            Stage::Sent {
                amount: 25,
                balance: Some(75)
            }
        );
        // a refusal keeps the window open with its reason
        pay.open(to, false);
        pay.give(25, &world, &mut Vec::new());
        pay.on_transaction(false, TRANS_GIFT, true, to, 25, "Refused");
        pay.on_balance(100);
        assert_eq!(pay.payee.as_ref().unwrap().stage, Stage::Failed("Refused".into()));
    }

    /// A tip received, or a dead region, is no answer: "sent" is said of a
    /// payment the server took.
    #[test]
    fn only_its_own_answer_makes_a_payment_sent() {
        let to = Uuid::from_u128(1);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.apply(NetEvent::Balance(100));
        let paying = || {
            let mut pay = PayUi::default();
            pay.open(to, false);
            pay.give(25, &world, &mut Vec::new());
            pay
        };
        let stage = |pay: &PayUi| pay.payee.as_ref().unwrap().stage.clone();
        let sent = |balance| Stage::Sent { amount: 25, balance };
        // a tip received while the answer is awaited
        let mut pay = paying();
        pay.on_transaction(true, TRANS_GIFT, true, Uuid::from_u128(9), 25, "");
        pay.on_balance(110);
        assert!(matches!(stage(&pay), Stage::Sending { .. }));
        pay.on_transaction(false, TRANS_GIFT, true, to, 25, "Refused");
        pay.on_balance(110);
        assert_eq!(stage(&pay), Stage::Failed("Refused".into()));
        // a grid that names no transaction, then one that refuses after all
        let mut pay = paying();
        pay.on_balance(75);
        assert_eq!(stage(&pay), sent(Some(75)));
        pay.on_transaction(false, TRANS_GIFT, true, to, 25, "Refused");
        assert_eq!(stage(&pay), Stage::Failed("Refused".into()));
        // no answer in time: not said sent, until it comes
        let mut pay = paying();
        let Some(since) = Instant::now().checked_sub(ANSWER_WAIT * 2) else {
            return;
        };
        pay.payee.as_mut().unwrap().stage = Stage::Sending { amount: 25, since };
        let mut frames = Frames::new();
        let theme = crate::theme::Theme::default();
        theme.apply(&frames.ctx, 1.0);
        let p = theme.palette();
        let none = (HashMap::new(), HashMap::new());
        let rules = Rules {
            classic: false,
            contactless: false,
            confirm: false,
            threshold: 0,
            reduce_motion: true,
        };
        frames.run(Vec::new(), &mut |ui: &mut egui::Ui| {
            pay.show(ui.ctx(), &p, &world, (&none.0, &none.1), rules);
        });
        assert_eq!(stage(&pay), Stage::Unanswered { amount: 25 });
        // the balance asked for something else says nothing of it, and Enter
        // does not pay a second time
        pay.on_balance(100);
        let enter = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        let mut sent_again = false;
        frames.run(vec![enter], &mut |ui: &mut egui::Ui| {
            sent_again |= !pay.show(ui.ctx(), &p, &world, (&none.0, &none.1), rules).is_empty();
        });
        assert!(!sent_again);
        assert_eq!(stage(&pay), Stage::Unanswered { amount: 25 });
        pay.on_transaction(true, TRANS_GIFT, true, to, 25, "");
        pay.on_balance(75);
        assert_eq!(stage(&pay), sent(Some(75)));
        // a late refusal is an earlier payment's
        pay.on_transaction(false, TRANS_GIFT, true, to, 25, "Refused");
        assert_eq!(stage(&pay), sent(Some(75)));
        // this grid names its transactions: an upload's cost is no answer
        pay.payee.as_mut().unwrap().stage = Stage::Edit;
        pay.give(25, &world, &mut Vec::new());
        pay.on_balance(40);
        assert!(matches!(stage(&pay), Stage::Sending { .. }));
        pay.on_transaction(false, TRANS_GIFT, true, to, 25, "Refused");
        assert_eq!(stage(&pay), Stage::Failed("Refused".into()));
    }

    /// On a grid that names no transaction, only a balance that went down by
    /// the payment answers it, whatever else moved it before.
    #[test]
    fn only_the_payments_own_debit_answers_it() {
        let to = Uuid::from_u128(1);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.apply(NetEvent::Balance(100));
        for (balances, taken) in [
            (vec![75], true),
            // asked for again, a tip, another expense
            (vec![100], false),
            (vec![110], false),
            (vec![70], false),
            // the payment after one of these
            (vec![150, 125], true),
            (vec![70, 45], true),
        ] {
            let mut pay = PayUi::default();
            pay.open(to, false);
            pay.give(25, &world, &mut Vec::new());
            for balance in &balances {
                assert!(matches!(pay.payee.as_ref().unwrap().stage, Stage::Sending { .. }));
                pay.on_balance(*balance);
            }
            let sent = matches!(pay.payee.as_ref().unwrap().stage, Stage::Sent { .. });
            assert_eq!(sent, taken, "{balances:?}");
            // the same for an object
            let mut pay = PayUi::default();
            object_paid(&mut pay, &world, 7, 25);
            for balance in &balances {
                assert!(!accepted(&pay));
                pay.on_balance(*balance);
            }
            assert_eq!(accepted(&pay), taken, "{balances:?}");
        }
    }

    /// 25 paid to an object of this owner, as its terminal does.
    fn object_paid(pay: &mut PayUi, world: &World, owner: u128, amount: i32) {
        let key = crate::world::objects::ObjKey { region: 0, local_id: 1 };
        let target = crate::interaction::Target {
            action: Action::Pay,
            clicked: key,
            clicked_id: Uuid::nil(),
            key,
            object: Uuid::nil(),
            root: Uuid::nil(),
            menu: false,
        };
        let mut state = Interactions::default();
        state.open_unchecked(target);
        state.dialog.as_mut().unwrap().props = Some(aurora_net::build::ObjectProps {
            owner_id: Uuid::from_u128(owner),
            ..Default::default()
        });
        state.paid = state.dialog.take();
        pay.object_receipt = Some(Receipt {
            amount,
            ..Receipt::default()
        });
        let command = NetCommand::PayObject {
            handle: 0,
            object: Uuid::from_u128(owner + 100),
            amount,
            description: String::new(),
        };
        pay.object_sent(&command, &state, world);
    }

    fn accepted(pay: &PayUi) -> bool {
        pay.object_receipt.as_ref().unwrap().answered
    }

    /// The late answer of a payment is not the next one's: an object's
    /// window says "accepted" of its own payment only.
    #[test]
    fn a_late_answer_accepts_no_other_object_s_payment() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.apply(NetEvent::Balance(100));
        let answer = |pay: &mut PayUi, success, owner, amount| {
            pay.on_transaction(success, TRANS_PAY_OBJECT, true, Uuid::from_u128(owner), amount, "");
            pay.on_balance(75);
        };
        let mut pay = PayUi::default();
        object_paid(&mut pay, &world, 7, 25);
        object_paid(&mut pay, &world, 8, 25);
        answer(&mut pay, true, 7, 25);
        assert!(!accepted(&pay), "the first object's");
        answer(&mut pay, true, 8, 10);
        assert!(!accepted(&pay), "another amount");
        answer(&mut pay, true, 8, 25);
        assert!(accepted(&pay));
        // twice the same: the second answer is the second payment's, a
        // refused one says nothing
        let mut pay = PayUi::default();
        object_paid(&mut pay, &world, 7, 25);
        object_paid(&mut pay, &world, 7, 25);
        answer(&mut pay, true, 7, 25);
        assert!(!accepted(&pay));
        answer(&mut pay, true, 7, 25);
        assert!(accepted(&pay));
        object_paid(&mut pay, &world, 7, 25);
        answer(&mut pay, false, 7, 25);
        assert!(!accepted(&pay) && pay.unanswered.is_empty());
        // the first one's answer, however late, is not the second one's
        object_paid(&mut pay, &world, 7, 25);
        object_paid(&mut pay, &world, 7, 25);
        answer(&mut pay, true, 7, 25);
        assert!(!accepted(&pay));
        answer(&mut pay, false, 7, 25);
        assert!(!accepted(&pay), "the second one is refused");
    }

    /// The same reply told twice answers one payment.
    #[test]
    fn a_reply_told_again_answers_no_other_payment() {
        let (agent, to) = (Uuid::from_u128(50), Uuid::from_u128(1));
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.apply(NetEvent::Balance(100));
        let reply = |id, success, kind, dest| NetEvent::MoneyTransaction {
            id: Uuid::from_u128(id),
            success,
            kind,
            source: agent,
            source_group: false,
            dest,
            dest_group: false,
            amount: 25,
            item: String::new(),
            description: "Refused".into(),
        };
        let mut pay = PayUi::default();
        object_paid(&mut pay, &world, 7, 25);
        object_paid(&mut pay, &world, 7, 25);
        let first = reply(1, true, TRANS_PAY_OBJECT, Uuid::from_u128(7));
        pay.on_money(&first, agent);
        pay.on_money(&first, agent);
        assert!(!accepted(&pay));
        pay.on_money(&reply(2, true, TRANS_PAY_OBJECT, Uuid::from_u128(7)), agent);
        assert!(accepted(&pay));
        // "Pay again": the first success told twice hides no refusal
        pay.open(to, false);
        pay.give(25, &world, &mut Vec::new());
        pay.pay_again();
        pay.give(25, &world, &mut Vec::new());
        let first = reply(3, true, TRANS_GIFT, to);
        pay.on_money(&first, agent);
        pay.on_money(&first, agent);
        pay.on_money(&reply(4, false, TRANS_GIFT, to), agent);
        assert_eq!(pay.payee.as_ref().unwrap().stage, Stage::Failed("Refused".into()));
    }

    /// "Pay again" after no answer: the late answer of the first attempt and
    /// the second one's are told apart, whichever is a refusal or lost.
    #[test]
    fn the_answers_of_two_attempts_are_told_apart() {
        let to = Uuid::from_u128(1);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.apply(NetEvent::Balance(100));
        let twice = || {
            let mut pay = PayUi::default();
            pay.open(to, false);
            pay.give(25, &world, &mut Vec::new());
            pay.payee.as_mut().unwrap().stage = Stage::Unanswered { amount: 25 };
            pay.pay_again();
            pay.give(25, &world, &mut Vec::new());
            pay
        };
        let answer = |pay: &mut PayUi, success, balance| {
            pay.on_transaction(success, TRANS_GIFT, true, to, 25, "Refused");
            pay.on_balance(balance);
            pay.payee.as_ref().unwrap().stage.clone()
        };
        let sent = |balance| Stage::Sent {
            amount: 25,
            balance: Some(balance),
        };
        // both taken, with the balance after the second
        let mut pay = twice();
        assert_eq!(answer(&mut pay, true, 75), sent(75));
        assert_eq!(answer(&mut pay, true, 50), sent(50));
        assert_eq!(answer(&mut pay, false, 50), sent(50), "none left to refuse");
        // the second refused after the first was taken
        let mut pay = twice();
        assert_eq!(answer(&mut pay, true, 75), sent(75));
        assert_eq!(answer(&mut pay, false, 75), Stage::Failed("Refused".into()));
        // the same, another debit told before any transaction is named
        let mut pay = twice();
        pay.on_balance(90);
        assert!(matches!(pay.payee.as_ref().unwrap().stage, Stage::Sending { .. }));
        assert_eq!(answer(&mut pay, true, 65), sent(65));
        assert_eq!(answer(&mut pay, false, 65), Stage::Failed("Refused".into()));
        // paid a third time once the first was taken: the second one's
        // answer is still awaited, and is not the third one's
        let mut pay = twice();
        assert_eq!(answer(&mut pay, true, 75), sent(75));
        pay.pay_again();
        assert_eq!(pay.unanswered.len(), 1);
        pay.give(25, &world, &mut Vec::new());
        assert_eq!(answer(&mut pay, true, 50), sent(50));
        assert_eq!(answer(&mut pay, false, 50), Stage::Failed("Refused".into()));
        // nothing left to wait for after the only payment's own answer
        pay.pay_again();
        pay.give(25, &world, &mut Vec::new());
        assert_eq!(answer(&mut pay, true, 25), sent(25));
        pay.pay_again();
        assert!(pay.unanswered.is_empty());
        // the same by the balance alone
        let mut pay = twice();
        pay.on_balance(75);
        assert_eq!(pay.payee.as_ref().unwrap().stage, sent(75));
        pay.pay_again();
        assert_eq!(pay.unanswered.len(), 1);
        let mut pay = twice();
        pay.on_balance(75);
        pay.on_balance(50);
        pay.pay_again();
        assert!(pay.unanswered.is_empty());
        // the first refused late, then the second taken
        let mut pay = twice();
        assert!(matches!(answer(&mut pay, false, 100), Stage::Sending { .. }));
        assert_eq!(answer(&mut pay, true, 75), sent(75));
        // the refusal of another amount, its payment forgotten since
        let mut pay = twice();
        pay.unanswered.clear();
        pay.on_transaction(false, TRANS_GIFT, true, to, 10, "Refused");
        assert!(matches!(pay.payee.as_ref().unwrap().stage, Stage::Sending { .. }));
        assert_eq!(answer(&mut pay, true, 75), sent(75));
        // a grid that names none, the first attempt lost
        let mut pay = twice();
        pay.on_balance(75);
        assert_eq!(pay.payee.as_ref().unwrap().stage, sent(75));
        assert!(pay.unanswered.is_empty());
    }

    /// One debit answers one payment, on a grid that names none.
    #[test]
    fn one_debit_does_not_answer_two_payments() {
        let to = Uuid::from_u128(1);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.apply(NetEvent::Balance(100));
        let sent = |pay: &PayUi| matches!(pay.payee.as_ref().unwrap().stage, Stage::Sent { .. });
        // a resident and an object paid the same at once
        let mut pay = PayUi::default();
        pay.open(to, false);
        pay.give(25, &world, &mut Vec::new());
        object_paid(&mut pay, &world, 7, 25);
        pay.on_balance(75);
        assert!(!sent(&pay) && !accepted(&pay), "not known which");
        pay.on_balance(50);
        assert!(sent(&pay));
        // another amount each: each its own
        let mut pay = PayUi::default();
        pay.open(to, false);
        pay.give(25, &world, &mut Vec::new());
        object_paid(&mut pay, &world, 7, 10);
        pay.on_balance(75);
        assert!(sent(&pay) && !accepted(&pay));
        pay.on_balance(65);
        assert!(accepted(&pay));
        // the window closed before the answer, then another resident paid
        let mut pay = PayUi::default();
        pay.open(Uuid::from_u128(2), false);
        pay.give(25, &world, &mut Vec::new());
        pay.open(to, false);
        pay.give(25, &world, &mut Vec::new());
        pay.on_balance(75);
        assert!(!sent(&pay), "the first resident's");
        pay.on_balance(50);
        assert!(sent(&pay));
        // the same, then an object paid
        let mut pay = PayUi::default();
        pay.open(Uuid::from_u128(2), false);
        pay.give(25, &world, &mut Vec::new());
        pay.open(to, false);
        object_paid(&mut pay, &world, 7, 25);
        pay.on_balance(75);
        assert!(!accepted(&pay), "the resident's");
        pay.on_balance(50);
        assert!(accepted(&pay));
        // a resident paid twice, the window "sent" by the first debit, then
        // an object: the second debit may be the resident's
        let mut twice = PayUi::default();
        twice.open(to, false);
        twice.give(25, &world, &mut Vec::new());
        twice.pay_again();
        twice.give(25, &world, &mut Vec::new());
        twice.on_balance(75);
        assert!(sent(&twice));
        world.apply(NetEvent::Balance(75));
        object_paid(&mut twice, &world, 7, 25);
        twice.on_balance(50);
        assert!(!accepted(&twice), "not known which");
        twice.on_balance(25);
        assert!(accepted(&twice));
        // another amount is the object's own, though the resident's second
        // payment is still awaited
        let mut twice = PayUi::default();
        twice.open(to, false);
        twice.give(25, &world, &mut Vec::new());
        twice.pay_again();
        twice.give(25, &world, &mut Vec::new());
        twice.on_balance(50);
        assert!(sent(&twice) && twice.awaited);
        world.apply(NetEvent::Balance(50));
        object_paid(&mut twice, &world, 7, 10);
        twice.on_balance(40);
        assert!(accepted(&twice) && twice.awaited);
    }

    /// After a login on a grid that names its transactions, one on a grid
    /// that does not: its balance is an answer again.
    #[test]
    fn a_new_session_forgets_how_the_last_grid_answered() {
        let to = Uuid::from_u128(1);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.apply(NetEvent::Balance(100));
        let mut pay = PayUi::default();
        pay.open(to, false);
        pay.give(25, &world, &mut Vec::new());
        pay.on_transaction(true, TRANS_GIFT, true, Uuid::from_u128(9), 25, "");
        pay.on_balance(75);
        assert!(matches!(pay.payee.as_ref().unwrap().stage, Stage::Sending { .. }));
        pay.session_over();
        assert!(pay.payee.is_none(), "the other account's payment");
        pay.open(to, false);
        pay.give(25, &world, &mut Vec::new());
        pay.on_balance(75);
        assert_eq!(
            pay.payee.as_ref().unwrap().stage,
            Stage::Sent {
                amount: 25,
                balance: Some(75)
            }
        );
    }

    /// A grid that names no transaction answers with the balance alone, which
    /// the world hands on after it took it (`App::receive_event`).
    #[test]
    fn a_balance_received_answers_the_payment() {
        let to = Uuid::from_u128(1);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.apply(NetEvent::Balance(100));
        for late in [false, true] {
            let mut pay = PayUi::default();
            pay.open(to, false);
            pay.give(25, &world, &mut Vec::new());
            if late {
                pay.payee.as_mut().unwrap().stage = Stage::Unanswered { amount: 25 };
            }
            let Some(NetEvent::Balance(balance)) = world.apply_received(NetEvent::Balance(75), Instant::now()) else {
                panic!("the balance is not handed on");
            };
            assert_eq!(world.balance, Some(75));
            pay.on_balance(balance);
            assert_eq!(
                pay.payee.as_ref().unwrap().stage,
                Stage::Sent {
                    amount: 25,
                    balance: Some(75)
                }
            );
            world.apply(NetEvent::Balance(100));
        }
    }

    #[test]
    fn the_payee_picture_is_asked_of_the_app() {
        // issue #1195: the card showed the initials, its picture never asked for
        let world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let (avatars, images) = (HashMap::new(), HashMap::new());
        let mut pay = PayUi::default();
        let id = Uuid::from_u128(1);
        pay.open(id, false);
        assert!(pay.payee_picture(&world, (&avatars, &images)).is_none());
        assert!(pay.wanted_pics.contains(&id));
        // a group with no insignia known asks for nothing
        pay.open(Uuid::from_u128(2), true);
        assert!(pay.payee_picture(&world, (&avatars, &images)).is_none());
        assert!(pay.wanted_images.is_empty());
    }

    #[test]
    fn the_message_is_cut_on_a_character_boundary() {
        let mut text = "é".repeat(100);
        truncate_bytes(&mut text, MESSAGE_BYTES);
        assert_eq!(text.len(), 126);
    }

    fn settle(frames: &mut Frames, mut draw: impl FnMut(&mut egui::Ui)) {
        for _ in 0..3 {
            frames.run(Vec::new(), &mut draw);
        }
    }

    fn replace_field(frames: &mut Frames, mut draw: impl FnMut(&mut egui::Ui), current: &str, replacement: &str) {
        click(frames, &mut draw, current);
        frames.run(
            vec![
                egui::Event::Key {
                    key: egui::Key::A,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::COMMAND,
                },
                egui::Event::Key {
                    key: egui::Key::A,
                    physical_key: None,
                    pressed: false,
                    repeat: false,
                    modifiers: egui::Modifiers::COMMAND,
                },
                egui::Event::Text(replacement.to_owned()),
            ],
            &mut draw,
        );
    }

    #[test]
    fn editing_resident_amount_or_quick_chip_cancels_pending_confirmation() {
        let library = std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load());
        let mut world = World::new(library);
        world.balance = Some(5000);
        let to = Uuid::from_u128(42);
        let confirm_rules = Rules {
            classic: false,
            contactless: false,
            confirm: true,
            threshold: 200,
            reduce_motion: true,
        };
        let avatars = HashMap::new();
        let images = HashMap::new();
        let mut frames = Frames::new();
        let theme = crate::theme::Theme::default();
        theme.apply(&frames.ctx, 1.0);
        let p = theme.palette();
        let mut pay = PayUi::default();
        pay.open(to, false);
        pay.payee.as_mut().unwrap().amount = "2000".into();

        let actions = std::cell::RefCell::new(Vec::new());
        let pay_2000 = aurora_i18n::tr!("ui-pay-amount", amount = money(2000));
        let pay_1000 = aurora_i18n::tr!("ui-pay-amount", amount = money(1000));
        let pay_confirm = aurora_i18n::tr!("common-pay");
        let chip = money(QUICK_AMOUNTS[0]);

        {
            let mut draw = |ui: &mut egui::Ui| {
                actions
                    .borrow_mut()
                    .extend(pay.show(ui.ctx(), &p, &world, (&avatars, &images), confirm_rules));
            };
            settle(&mut frames, &mut draw);
            click(&mut frames, &mut draw, &pay_2000);
        }
        assert_eq!(pay.payee.as_ref().unwrap().stage, Stage::Confirm(2000));
        assert!(actions.borrow().is_empty());

        // Typing a new amount while the confirmation waits clears Stage::Confirm.
        {
            let mut draw = |ui: &mut egui::Ui| {
                actions
                    .borrow_mut()
                    .extend(pay.show(ui.ctx(), &p, &world, (&avatars, &images), confirm_rules));
            };
            replace_field(&mut frames, &mut draw, "2000", "1000");
        }
        assert_eq!(pay.payee.as_ref().unwrap().stage, Stage::Edit);
        assert_eq!(pay.payee.as_ref().unwrap().amount, "1000");
        assert!(actions.borrow().is_empty());

        // Paying again confirms and sends 1000, never 2000.
        {
            let mut draw = |ui: &mut egui::Ui| {
                actions
                    .borrow_mut()
                    .extend(pay.show(ui.ctx(), &p, &world, (&avatars, &images), confirm_rules));
            };
            settle(&mut frames, &mut draw);
            click(&mut frames, &mut draw, &pay_1000);
        }
        assert_eq!(pay.payee.as_ref().unwrap().stage, Stage::Confirm(1000));
        {
            let mut draw = |ui: &mut egui::Ui| {
                actions
                    .borrow_mut()
                    .extend(pay.show(ui.ctx(), &p, &world, (&avatars, &images), confirm_rules));
            };
            settle(&mut frames, &mut draw);
            click(&mut frames, &mut draw, pay_confirm);
        }
        assert!(
            matches!(
                actions.borrow().as_slice(),
                [PayAction::Send(cmd)] if matches!(cmd.as_ref(), NetCommand::PayResident { amount: 1000, .. })
            ),
            "expected PayResident for 1000"
        );

        // Clicking a quick-amount chip also cancels a pending confirmation.
        actions.borrow_mut().clear();
        pay.open(to, false);
        pay.payee.as_mut().unwrap().amount = "2000".into();
        pay.payee.as_mut().unwrap().stage = Stage::Confirm(2000);
        {
            let mut draw = |ui: &mut egui::Ui| {
                actions
                    .borrow_mut()
                    .extend(pay.show(ui.ctx(), &p, &world, (&avatars, &images), confirm_rules));
            };
            settle(&mut frames, &mut draw);
            click(&mut frames, &mut draw, &chip);
        }
        assert_eq!(pay.payee.as_ref().unwrap().stage, Stage::Edit);
        assert_eq!(pay.payee.as_ref().unwrap().amount, QUICK_AMOUNTS[0].to_string());

        // Legacy style clears Stage::Confirm if the amount field receives text while confirmation is open.
        let classic_rules = Rules {
            classic: true,
            ..confirm_rules
        };
        pay.payee.as_mut().unwrap().amount = "2000".into();
        pay.payee.as_mut().unwrap().stage = Stage::Edit;
        let mut frames_classic = Frames::new();
        theme.apply(&frames_classic.ctx, 1.0);
        // Focus the Legacy amount field first, then open Stage::Confirm and type a new digit.
        settle(&mut frames_classic, |ui: &mut egui::Ui| {
            let _ = pay.show(ui.ctx(), &p, &world, (&avatars, &images), classic_rules);
        });
        click(
            &mut frames_classic,
            &mut |ui: &mut egui::Ui| {
                let _ = pay.show(ui.ctx(), &p, &world, (&avatars, &images), classic_rules);
            },
            "2000",
        );
        pay.payee.as_mut().unwrap().stage = Stage::Confirm(2000);
        frames_classic.run(
            vec![
                egui::Event::Key {
                    key: egui::Key::A,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::COMMAND,
                },
                egui::Event::Key {
                    key: egui::Key::A,
                    physical_key: None,
                    pressed: false,
                    repeat: false,
                    modifiers: egui::Modifiers::COMMAND,
                },
                egui::Event::Text("1000".into()),
            ],
            &mut |ui: &mut egui::Ui| {
                let _ = pay.show(ui.ctx(), &p, &world, (&avatars, &images), classic_rules);
            },
        );
        assert_eq!(pay.payee.as_ref().unwrap().stage, Stage::Edit);
        assert_eq!(pay.payee.as_ref().unwrap().amount, "1000");
    }

    #[test]
    fn editing_object_amount_or_quick_chip_cancels_pending_confirmation() {
        let library = std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load());
        let mut world = World::new(library);
        for event in crate::demo::events().into_iter().chain(crate::demo::action_events()) {
            world.apply(event);
        }
        world.balance = Some(5000);
        let idx = world.objects.index_of_uuid(&crate::demo::action_id(972)).unwrap();
        let target = crate::interaction::menu_target(&world, idx, Action::Pay).unwrap();
        let mut state = Interactions::default();
        state.open_unchecked(target);
        state.on_properties(&[aurora_net::build::ObjectProps {
            object_id: target.root,
            name: "Tip Jar".into(),
            ..Default::default()
        }]);
        state.on_prices(target.object, 0, vec![10, 50, 100, 500]);
        state.dialog.as_mut().unwrap().amount = "2000".into();

        let confirm_rules = Rules {
            classic: false,
            contactless: false,
            confirm: true,
            threshold: 200,
            reduce_motion: true,
        };
        let mut frames = Frames::new();
        let theme = crate::theme::Theme::default();
        theme.apply(&frames.ctx, 1.0);
        let p = theme.palette();
        let mut pay = PayUi::default();
        let confirm = egui::Id::unique("pay_object_confirm");
        let asked = |ctx: &egui::Context| ctx.data(|data| data.get_temp::<i32>(confirm));
        let sent = std::cell::Cell::new(None);
        let pay_2000 = aurora_i18n::tr!("ui-pay-amount", amount = money(2000));
        let pay_1000 = aurora_i18n::tr!("ui-pay-amount", amount = money(1000));
        let pay_confirm = aurora_i18n::tr!("common-pay");
        let chip_10 = money(10);

        {
            let mut draw = |ui: &mut egui::Ui| {
                if let Some(a) = pay.show_object(ui.ctx(), &p, &mut state, &world, confirm_rules) {
                    sent.set(Some(a));
                }
            };
            settle(&mut frames, &mut draw);
            click(&mut frames, &mut draw, &pay_2000);
        }
        assert_eq!(asked(&frames.ctx), Some(2000));
        assert_eq!(sent.get(), None);

        // Typing a new amount while the confirmation waits clears pay_object_confirm.
        {
            let mut draw = |ui: &mut egui::Ui| {
                if let Some(a) = pay.show_object(ui.ctx(), &p, &mut state, &world, confirm_rules) {
                    sent.set(Some(a));
                }
            };
            replace_field(&mut frames, &mut draw, "2000", "1000");
        }
        assert_eq!(asked(&frames.ctx), None);
        assert_eq!(state.dialog.as_ref().unwrap().amount, "1000");
        assert_eq!(sent.get(), None);

        // Paying again confirms and returns 1000, never 2000.
        {
            let mut draw = |ui: &mut egui::Ui| {
                if let Some(a) = pay.show_object(ui.ctx(), &p, &mut state, &world, confirm_rules) {
                    sent.set(Some(a));
                }
            };
            settle(&mut frames, &mut draw);
            click(&mut frames, &mut draw, &pay_1000);
        }
        assert_eq!(asked(&frames.ctx), Some(1000));
        {
            let mut draw = |ui: &mut egui::Ui| {
                if let Some(a) = pay.show_object(ui.ctx(), &p, &mut state, &world, confirm_rules) {
                    sent.set(Some(a));
                }
            };
            settle(&mut frames, &mut draw);
            click(&mut frames, &mut draw, pay_confirm);
        }
        assert_eq!(sent.get(), Some(1000));

        // Clicking a quick-amount chip while confirmation waits also clears it.
        sent.set(None);
        frames.ctx.data_mut(|data| data.insert_temp(confirm, 2000_i32));
        {
            let mut draw = |ui: &mut egui::Ui| {
                if let Some(a) = pay.show_object(ui.ctx(), &p, &mut state, &world, confirm_rules) {
                    sent.set(Some(a));
                }
            };
            settle(&mut frames, &mut draw);
            click(&mut frames, &mut draw, &chip_10);
        }
        assert_eq!(asked(&frames.ctx), None);
        assert_eq!(state.dialog.as_ref().unwrap().amount, "10");
        assert_eq!(sent.get(), None);
    }
}
