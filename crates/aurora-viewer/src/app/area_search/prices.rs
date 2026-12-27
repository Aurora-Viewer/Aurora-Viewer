// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] newview/llfloaterpay.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] llprimitive/lllslconstants.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! The prices of the vendors Area Search lists: objects paid through a script
//! (llSetPayPrice), which have no sale price of their own. The question and
//! its answer are those of the Pay window (RequestPayPrice, PayPriceReply;
//! LLFloaterPay::processPayPriceReply, indra/newview/llfloaterpay.cpp).
//!
//! Deliberate difference: Firestorm's Area Search knows the sale price only.
//! No reference viewer asks for many pay prices, so they are asked for a few
//! at a time, those of the agent's own level first, and only while the window
//! is open (its tile of what is for sale always shows).

use crate::ui::area_search::PayPrice;
use crate::ui::context::flags::TAKES_MONEY;
use crate::world::objects::{Object, ObjectStore};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Questions sent at once, at each reading of the list.
const BATCH: usize = 16;
const IN_FLIGHT: usize = 32;
const TIMEOUT: Duration = Duration::from_secs(30);
/// An object that stays silent is left alone after this many questions,
/// until Refresh.
const TRIES: u8 = 2;
/// PAY_PRICE_HIDE (indra/llprimitive/lllslconstants.h): the script takes no free amount.
const HIDE: i32 = -1;

struct Asked {
    at: Instant,
    tries: u8,
}

impl Asked {
    fn waiting(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.at) < TIMEOUT
    }

    /// Its answer is awaited, or it is asked once more.
    fn may_answer(&self, now: Instant) -> bool {
        self.waiting(now) || self.tries < TRIES
    }
}

#[derive(Default)]
pub(super) struct Prices {
    /// What each object answered: None without a set price (a tip jar).
    known: HashMap<Uuid, Option<PayPrice>>,
    /// Known, and to ask again: the old price shows meanwhile.
    old: HashSet<Uuid>,
    asked: HashMap<Uuid, Asked>,
    /// When a question of this window was last answered.
    pub last_answer: Option<Instant>,
}

impl Prices {
    /// Forget the answers, on leaving the region. The questions still in
    /// flight stay counted.
    pub fn clear(&mut self, now: Instant) {
        self.known.clear();
        self.old.clear();
        self.asked.retain(|_, a| a.waiting(now));
    }

    /// Ask again for every price, on Refresh or on opening the window again.
    /// The questions still in flight stay counted: this cannot go around the
    /// limit.
    pub fn renew(&mut self, now: Instant) {
        self.old = self.known.keys().copied().collect();
        self.asked.retain(|_, a| a.waiting(now));
    }

    pub fn knows(&self, id: &Uuid) -> bool {
        self.known.contains_key(id)
    }

    pub fn is_old(&self, id: &Uuid) -> bool {
        self.old.contains(id)
    }

    /// Silent after all its questions: nothing more is asked or awaited.
    pub fn left_alone(&self, id: &Uuid, now: Instant) -> bool {
        self.asked.get(id).is_some_and(|a| !a.may_answer(now))
    }

    pub fn retain(&mut self, exists: impl Fn(&Uuid) -> bool) {
        self.known.retain(|id, _| exists(id));
        self.old.retain(&exists);
        // a question in flight counts even when its object is gone
        self.asked.retain(|id, a| a.at.elapsed() < TIMEOUT || exists(id));
    }

    /// An answer of the region, to this window or to the Pay window.
    pub fn on_reply(&mut self, object: Uuid, default: i32, buttons: &[i32]) {
        let ours = self.asked.remove(&object).is_some();
        if ours {
            self.last_answer = Some(Instant::now());
        }
        // the Pay window's own question brings a known price up to date
        if ours || self.known.contains_key(&object) {
            self.known.insert(object, set_price(default, buttons));
            self.old.remove(&object);
        }
    }

    /// The price of an object paid at these prims, the lowest of them, and
    /// whether one has yet to say: not once it is left alone, silent.
    pub fn of(&self, prims: &[Uuid], now: Instant) -> (Option<PayPrice>, bool) {
        let mut waiting = false;
        let mut price: Option<PayPrice> = None;
        for id in prims {
            match self.known.get(id) {
                None => waiting |= self.asked.get(id).is_none_or(|a| a.may_answer(now)),
                Some(None) => {}
                Some(Some(p)) => {
                    price = Some(price.map_or(*p, |q| PayPrice {
                        amount: q.amount.min(p.amount),
                        several: q.several || p.several || q.amount != p.amount,
                    }));
                }
            }
        }
        (price, waiting)
    }

    /// The prims to ask now, among `wanted` in its order.
    pub fn next_to_ask(&mut self, wanted: impl IntoIterator<Item = Uuid>, now: Instant) -> Vec<Uuid> {
        let in_flight = self.asked.values().filter(|a| a.waiting(now)).count();
        let room = IN_FLIGHT.saturating_sub(in_flight).min(BATCH);
        let mut out = Vec::new();
        for id in wanted {
            if out.len() >= room {
                break;
            }
            if self.knows(&id) && !self.is_old(&id) {
                continue;
            }
            let tries = match self.asked.get(&id) {
                Some(a) if a.waiting(now) || !a.may_answer(now) => continue,
                Some(a) => a.tries,
                None => 0,
            };
            self.asked.insert(id, Asked { at: now, tries: tries + 1 });
            out.push(id);
        }
        out
    }
}

/// The set price in an answer, None when the object takes a free amount.
///
/// A script sets a price in one of two ways: it hides the free amount and
/// leaves buttons, or it fills the free amount with the only button's price.
/// Anything else (a free amount beside suggested ones) is a tip jar's.
fn set_price(default: i32, buttons: &[i32]) -> Option<PayPrice> {
    let offered = || buttons.iter().copied().filter(|v| *v > 0);
    let amount = offered().min()?;
    let several = offered().any(|v| v != amount);
    (default == HIDE || (!several && default == amount)).then_some(PayPrice { amount, several })
}

/// The prims of a row that take payment: the object itself, else the linked
/// parts that do (a wall of vendors). A linked part listed on its own row
/// counts only when it takes payment itself, not for its root.
pub(super) fn payable(store: &ObjectStore, o: &Object) -> Vec<Uuid> {
    if o.update_flags & TAKES_MONEY != 0 {
        return vec![o.full_id];
    }
    store
        .children_of(&o.key)
        .iter()
        .filter_map(|i| store.get(*i))
        .filter(|part| !part.is_avatar() && part.update_flags & TAKES_MONEY != 0)
        .map(|part| part.full_id)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn price(amount: i32, several: bool) -> Option<PayPrice> {
        Some(PayPrice { amount, several })
    }

    fn ids(range: std::ops::RangeInclusive<u128>) -> Vec<Uuid> {
        range.map(Uuid::from_u128).collect()
    }

    #[test]
    fn a_vendor_has_a_set_price_and_a_tip_jar_none() {
        assert_eq!(set_price(-1, &[180, -1, -1, -1]), price(180, false), "free amount hidden");
        assert_eq!(set_price(250, &[250, -1, -1, -1]), price(250, false), "the price filled in");
        assert_eq!(set_price(-1, &[500, 100, -1, 250]), price(100, true), "from the lowest");
        assert_eq!(set_price(-1, &[75, 75, -1, -1]), price(75, false), "the same price twice");
        assert_eq!(set_price(-2, &[50, 100, 250, 500]), None, "a tip jar's suggestions");
        assert_eq!(set_price(100, &[50, 100, 250, 500]), None);
        assert_eq!(set_price(-2, &[100, -1, -1, -1]), None, "one suggestion, any amount taken");
        assert_eq!(set_price(-2, &[-2, -2, -2, -2]), None, "no llSetPayPrice");
        assert_eq!(set_price(-1, &[-1, -1, -1, -1]), None);
        assert_eq!(set_price(-1, &[]), None);
        assert_eq!(set_price(-1, &[0, i32::MIN]), None);
    }

    #[test]
    fn prices_are_asked_a_few_at_a_time_and_a_silent_object_twice() {
        let now = Instant::now();
        let mut prices = Prices::default();
        let all = ids(1..=100);
        for _ in 0..IN_FLIGHT / BATCH {
            assert_eq!(prices.next_to_ask(all.iter().copied(), now).len(), BATCH);
        }
        assert!(prices.next_to_ask(all.iter().copied(), now).is_empty(), "the limit in flight");
        prices.renew(now);
        assert!(
            prices.next_to_ask(all.iter().copied(), now).is_empty(),
            "Refresh does not go around it"
        );
        prices.on_reply(all[0], -1, &[10]);
        assert_eq!(prices.next_to_ask(all.iter().copied(), now), [all[IN_FLIGHT]], "the next in order");

        let one = [all[1]];
        let second = now + TIMEOUT;
        assert_eq!(prices.next_to_ask(one, second), one);
        let third = second + TIMEOUT;
        assert_eq!(prices.of(&one, second), (None, true), "it may still answer");
        assert!(!prices.left_alone(&one[0], second));
        assert!(prices.next_to_ask(one, third).is_empty(), "left alone");
        assert_eq!(prices.of(&one, third), (None, false), "no longer waited for");
        assert!(prices.left_alone(&one[0], third));
        prices.renew(third);
        assert_eq!(prices.of(&one, third), (None, true));
        assert_eq!(prices.next_to_ask(one, third), one, "until Refresh");
    }

    #[test]
    fn a_known_price_shows_while_it_is_asked_again() {
        let now = Instant::now();
        let mut prices = Prices::default();
        let one = [Uuid::from_u128(1)];
        prices.next_to_ask(one, now);
        prices.on_reply(one[0], -1, &[10]);
        assert!(prices.next_to_ask(one, now).is_empty());
        prices.renew(now);
        assert_eq!(prices.of(&one, now), (price(10, false), false), "the old price");
        assert_eq!(prices.next_to_ask(one, now), one);
        prices.on_reply(one[0], -1, &[20]);
        assert_eq!(prices.of(&one, now), (price(20, false), false));
        assert!(prices.next_to_ask(one, now).is_empty(), "up to date");
        prices.clear(now);
        assert_eq!(prices.of(&one, now), (None, true), "another region");
    }

    #[test]
    fn only_a_question_of_this_window_or_a_known_price_takes_an_answer() {
        let now = Instant::now();
        let mut prices = Prices::default();
        let [a, b] = [1, 2].map(Uuid::from_u128);
        prices.on_reply(a, -1, &[10]);
        assert_eq!(prices.of(&[a], now), (None, true), "the Pay window's");
        prices.next_to_ask([a, b], now);
        prices.on_reply(a, -1, &[10]);
        assert_eq!(prices.of(&[a], now), (price(10, false), false));
        prices.on_reply(a, -1, &[20]);
        assert_eq!(prices.of(&[a, b], now), (price(20, false), true), "changed, seen by the Pay window");
        prices.on_reply(b, -1, &[15]);
        assert_eq!(prices.of(&[a, b], now), (price(15, true), false), "several parts: from the lowest");
        prices.on_reply(b, -2, &[1, 5]);
        assert_eq!(prices.of(&[b], now), (None, false), "became a tip jar");
        assert_eq!(prices.of(&[], now), (None, false));
        prices.retain(|id| *id == b);
        assert_eq!(prices.of(&[a], now), (None, true));
    }
}
