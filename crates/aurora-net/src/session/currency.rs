// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llcurrencyuimanager.cpp, newview/llcurrencyuimanager.h,
//   newview/llfloaterbuyland.cpp, newview/llfloaterbuyland.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! L$ and land purchase commands: one XML-RPC exchange each with the grid's
//! helper pages (`crate::currency`, `crate::land_tool`), answered as an
//! event.

use super::{EqMessage, Session};
use crate::currency::{self, CurrencyQuote, Password};
use crate::land_tool::{self, LandToolBuy};
use crate::types::NetEvent;
use tokio::sync::mpsc;

/// Where a helper's answer goes: to the session that asked, which tells the
/// viewer. The viewer's events are shared by every session, and an answer
/// names no purchase: a late one would release what the next login, of another
/// account maybe, has pending.
struct Answers(mpsc::UnboundedSender<EqMessage>);

impl Answers {
    fn send(&self, answer: NetEvent) {
        if self.0.send(EqMessage::Answer(Box::new(answer))).is_err() {
            log::info!("the answer of a purchase helper came after its session: dropped");
        }
    }
}

impl Session<'_> {
    fn answers(&self) -> Answers {
        Answers(self.eq_tx.clone())
    }

    /// LLCurrencyUIManager::Impl::updateCurrencyInfo.
    pub(super) fn currency_quote(&mut self, helper: String, amount: i32) {
        let params = currency::quote_params(self.login.agent_id, self.login.secure_session_id, amount);
        let http = self.sh.http.clone();
        let answers = self.answers();
        tokio::spawn(async move {
            let result = currency::call(&http, &helper, currency::PAGE, "getCurrencyQuote", params)
                .await
                .and_then(|r| currency::parse_quote(&r));
            answers.send(NetEvent::CurrencyQuote { amount, result });
        });
    }

    /// LLCurrencyUIManager::Impl::startCurrencyBuy.
    pub(super) fn buy_currency(&mut self, helper: String, quote: CurrencyQuote, password: Password) {
        log::info!("buyCurrency: L$ {}", quote.amount);
        if let Some(refused) = currency::password_refused(&helper, &password) {
            log::warn!("buyCurrency: the helper is not https, the password is not sent");
            let _ = self.sh.events.send(NetEvent::CurrencyBought(Err(refused)));
            return;
        }
        let params = currency::buy_params(self.login.agent_id, self.login.secure_session_id, &quote, &password);
        let http = self.sh.http.clone();
        let answers = self.answers();
        tokio::spawn(async move {
            let result = currency::call(&http, &helper, currency::PAGE, "buyCurrency", params)
                .await
                .and_then(|r| currency::parse_buy(&r));
            match &result {
                Ok(()) => log::info!("buyCurrency: accepted"),
                Err(e) => log::warn!("buyCurrency: refused ({})", e.message),
            }
            answers.send(NetEvent::CurrencyBought(result));
        });
    }

    /// LLFloaterBuyLandUI::updateWebSiteInfo.
    pub(super) fn land_tool_preflight(&mut self, helper: String, billable_area: i32, currency_buy: i32) {
        let params = land_tool::preflight_params(self.login.agent_id, self.login.secure_session_id, billable_area, currency_buy);
        let http = self.sh.http.clone();
        let answers = self.answers();
        tokio::spawn(async move {
            let result = currency::call(&http, &helper, land_tool::PAGE, "preflightBuyLandPrep", params)
                .await
                .and_then(|r| land_tool::parse_preflight(&r));
            answers.send(NetEvent::LandToolPreflight {
                billable_area,
                currency_buy,
                result,
            });
        });
    }

    /// LLFloaterBuyLandUI::runWebSitePrep.
    pub(super) fn land_tool_buy(&mut self, helper: String, request: LandToolBuy) {
        log::info!("buyLandPrep: {} m², L$ {}", request.billable_area, request.currency_buy);
        if let Some(refused) = currency::password_refused(&helper, &request.password) {
            log::warn!("buyLandPrep: the helper is not https, the password is not sent");
            let _ = self.sh.events.send(NetEvent::LandToolPrepared(Err(refused)));
            return;
        }
        let params = land_tool::buy_params(self.login.agent_id, self.login.secure_session_id, &request);
        let http = self.sh.http.clone();
        let answers = self.answers();
        tokio::spawn(async move {
            let result = currency::call(&http, &helper, land_tool::PAGE, "buyLandPrep", params)
                .await
                .and_then(|r| land_tool::parse_buy(&r));
            match &result {
                Ok(()) => log::info!("buyLandPrep: accepted"),
                Err(e) => log::warn!("buyLandPrep: refused ({})", e.message),
            }
            answers.send(NetEvent::LandToolPrepared(result));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A purchase accepted after the logout is not told to the next session.
    #[test]
    fn a_helper_s_answer_ends_with_its_session() {
        let (session, mut received) = mpsc::unbounded_channel();
        let answers = Answers(session);
        answers.send(NetEvent::LandToolPrepared(Ok(())));
        let Ok(EqMessage::Answer(answer)) = received.try_recv() else {
            panic!("told to the session that asked");
        };
        assert!(matches!(*answer, NetEvent::LandToolPrepared(Ok(()))));
        // over: the answer has nowhere to go
        drop(received);
        answers.send(NetEvent::LandToolPrepared(Ok(())));
        assert!(answers.0.is_closed());
    }
}
