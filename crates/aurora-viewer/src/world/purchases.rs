// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloaterbuy.cpp, newview/llfloaterbuycontents.cpp,
//   newview/llviewermessage.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Aurora's default folder for in-world purchases (Inventory › right-click a
//! folder › Use as default folder for › Purchases). A visible difference:
//! Firestorm has no such option (its Use as default for covers uploads).
//! There, LLFloaterBuy::onClickBuy sends Objects and
//! LLFloaterBuyContents::onClickBuy the inventory root in `ObjectBuy`, and
//! inventory_task_offer_callback accepts an object's offer into the default
//! folder of its type. Both messages already carry the destination, so the
//! viewer only names another folder; the server and the protocol are
//! unchanged, and nothing is written anywhere others can read.
//!
//! - **Buy** (Buy Copy, Buy Original, Buy Contents): `ObjectBuy` names the
//!   chosen folder. Buy Contents gets its new folder made inside it.
//! - **Vendors**: an object's inventory offer counts as a purchase when its
//!   owner is one we paid through Pay in the last 5 minutes (networked
//!   vendors deliver from another object of the same owner). The rule goes by
//!   owner, not by object: any payment to an object, a rent box or a tip jar
//!   included, opens that window for every object of its owner, so the same
//!   owner's free gift giver or notecard giver files there too. Each owner
//!   paid has its own window. Offers from objects whose owner was not paid
//!   (gift givers, HUDs, unpackers) keep Firestorm's folder.
//!
//! Until a folder is chosen, or once it is gone (deleted, in the Trash, no
//! longer a valid destination), everything goes where Firestorm sends it. So
//! does a purchase while RLVa's folder locks would refuse moving an item from
//! that folder to the chosen one (`rlva_item_filing_allowed`): a delivery
//! never enters or leaves a locked folder that it would not have otherwise.

use super::World;
use super::inventory::{Inventory, actions};
use super::notifications::im;
use aurora_net::{InstantMessage, NetCommand};
use std::collections::VecDeque;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// How long after a payment the payee's objects' offers count as its
/// delivery. Most arrive in seconds; networked vendors relaying through
/// their own web servers can take a minute or two under lag.
const WINDOW: Duration = Duration::from_secs(5 * 60);
/// Recent payments and pending purchase offers kept at most.
const LIMIT: usize = 64;

#[derive(Default)]
pub struct Purchases {
    /// The chosen folder (`InventoryPreferences::purchase_folder`), nil for
    /// none. Set by the app from its preferences every frame.
    pub folder: Uuid,
    /// The owners of the objects we paid, with when.
    paid: VecDeque<(Uuid, Instant)>,
    /// Offers judged deliveries of a purchase when they arrived, by their
    /// notification id, which rises with each arrival: oldest first, past
    /// `LIMIT` the oldest is let go, the newer keep their routing.
    offers: VecDeque<u64>,
}

impl Purchases {
    /// A payment to an object owned by `owner` was sent.
    pub fn paid(&mut self, owner: Uuid, agent: Uuid, now: Instant) {
        if owner.is_nil() || owner == agent {
            return;
        }
        self.paid.retain(|(o, _)| *o != owner);
        if self.paid.len() >= LIMIT {
            self.paid.pop_front();
        }
        self.paid.push_back((owner, now));
    }

    /// An object's inventory offer arrived (notification `id`). Its sender id
    /// is the object's owner (process_improved_im's `from_id`).
    pub fn offer(&mut self, offer: &InstantMessage, id: u64, now: Instant) {
        if self.is_purchase(offer, now) {
            self.keep(id);
        }
    }

    /// Whether an object's inventory offer arriving `now` is a purchase
    /// delivery.
    pub fn is_purchase(&self, offer: &InstantMessage, now: Instant) -> bool {
        !self.folder.is_nil()
            && offer.dialog == im::TASK_INVENTORY_OFFERED
            && !offer.from_agent_id.is_nil()
            && self
                .paid
                .iter()
                .any(|(owner, when)| *owner == offer.from_agent_id && now.saturating_duration_since(*when) <= WINDOW)
    }

    /// Offer `id` is a purchase delivery: its acceptance goes to the folder.
    /// An offer given back its ordinary filing (RLVa or its shared gifts
    /// turned off) takes its place by arrival, not the newest one.
    pub fn keep(&mut self, id: u64) {
        let Err(at) = self.offers.binary_search(&id) else {
            return;
        };
        // an offer never answered (expired, cleared) is let go, the oldest
        // first, so the newer ones keep their routing: past the limit, an
        // older one given back is the one let go
        if self.offers.len() >= LIMIT {
            if at == 0 {
                return;
            }
            self.offers.pop_front();
            self.offers.insert(at - 1, id);
        } else {
            self.offers.insert(at, id);
        }
    }

    /// Offer `id` is filed elsewhere (RLVa's #RLV): no purchase routing.
    pub fn forget(&mut self, id: u64) {
        self.offers.retain(|o| *o != id);
    }

    /// The owner of the object paid last (the demo's vendor answers as it).
    pub fn last_paid(&self) -> Option<Uuid> {
        self.paid.back().map(|(owner, _)| *owner)
    }
}

/// The viewers' own folders at the inventory root, never a purchase folder
/// nor above one: Aurora's and Firestorm's (bridge, AO, client assets) and
/// RLVa's shared folder (RLV_ROOT_FOLDER).
const RESERVED: [&str; 3] = ["#Aurora", "#Firestorm", "#RLV"];

/// Whether folder `id` may be the purchase folder: a folder the user made,
/// which new entries can go in (`actions::destination`), and every folder
/// from it up to the root one the user made too. One exception: the user's
/// folders inside Objects, where people sort what they buy (Objects itself
/// stays out, it is where purchases go without the option). So never a
/// system folder (Objects, Trash, Library, Marketplace Listings, Received
/// Items, My Outfits…) nor a folder inside one but Objects, nor #Aurora,
/// #Firestorm, #RLV or a folder inside them. Both menu styles show the
/// entry only where it holds.
pub fn holds(inv: &Inventory, id: Uuid) -> bool {
    if id == inv.root || !actions::destination(inv, id) || !actions::under(inv, id, inv.root) {
        return false;
    }
    let objects = actions::system(inv, 6);
    actions::ancestors(inv, id).take_while(|a| *a != inv.root).all(|a| {
        (a != id && Some(a) == objects)
            || inv.folders.get(&a).is_some_and(|f| {
                f.info.type_default == -1 && !(f.info.parent == inv.root && RESERVED.iter().any(|r| f.info.name.eq_ignore_ascii_case(r)))
            })
    })
}

impl World {
    /// The chosen purchase folder for a delivery the server would file in
    /// `default`, when it can still take it.
    pub fn purchase_folder(&self, default: Uuid) -> Option<Uuid> {
        let folder = self.purchases.folder;
        (!folder.is_nil() && holds(&self.inventory, folder) && self.rlva_item_filing_allowed(default, folder)).then_some(folder)
    }

    /// The answer to offer `id` goes out: a purchase that is kept goes to the
    /// chosen folder. Returns whether it did, so that Received items filing
    /// leaves it there.
    pub(crate) fn purchase_answer(&mut self, id: u64, commands: &mut [NetCommand]) -> bool {
        let Some(at) = self.purchases.offers.iter().position(|o| *o == id) else {
            return false;
        };
        self.purchases.offers.remove(at);
        let mut routed = false;
        for command in commands.iter_mut() {
            if let NetCommand::SendImDialog {
                dialog: im::TASK_INVENTORY_ACCEPTED,
                bucket,
                ..
            } = command
                && let Ok(default) = Uuid::from_slice(bucket)
                && let Some(folder) = self.purchase_folder(default)
            {
                *bucket = folder.as_bytes().to_vec();
                routed = true;
            }
        }
        routed
    }

    /// An outgoing purchase (`ObjectBuy`) goes to the chosen folder.
    pub(crate) fn route_purchase(&self, command: &mut NetCommand) {
        if let NetCommand::BuyObject { folder, .. } = command
            && let Some(chosen) = self.purchase_folder(*folder)
        {
            *folder = chosen;
        }
    }
}

#[cfg(test)]
mod tests;
