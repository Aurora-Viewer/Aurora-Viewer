// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] newview/llviewermessage.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/skins/default/xui/en/notifications.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Translated to Rust and modified by the Aurora Viewer contributors from
// December 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! A script's link offer (llLoadURL): its card names the object and its
//! owner, a resident or a group, as the LoadWebPage notice of the Second
//! Life viewer, Firestorm and Alchemy does ("From object: …, owner: …",
//! callback_load_url_name in indra/newview/llviewermessage.cpp, the same in
//! the three). The owner is on a line of its own (`dialog_names::owned`),
//! as in a script's menu.
//!
//! The simulator sends the owner's id only. The three viewers show nothing
//! until the name arrives; here the card shows at once with the id, and is
//! written again with the name, as an object's gift (`inventory_offers.rs`).

use super::names::NameScope;
use super::notifications::{Data, Kind, NameLink, NameTarget};
use super::{World, dialog_names};
use uuid::Uuid;

/// What the text of a link offer's card is written from.
#[derive(Debug, Clone)]
pub(super) struct LinkOffer {
    /// Its entry in the notification centre.
    notification: u64,
    object: Uuid,
    /// As shown (`dialog_names::shown`).
    object_name: String,
    owner: Uuid,
    owner_is_group: bool,
    /// The script's message, then the address.
    text: String,
}

impl World {
    /// process_load_url, once nothing drops the offer.
    pub(super) fn on_link_offer(&mut self, object: (Uuid, &str), owner: Uuid, owner_is_group: bool, message: &str, url: String) {
        let mut offer = LinkOffer {
            notification: 0,
            object: object.0,
            object_name: dialog_names::shown(object.1).into_owned(),
            owner,
            owner_is_group,
            text: format!("{message}\n{url}"),
        };
        if !owner.is_nil() && self.link_offer_owner(&offer).is_none() {
            if owner_is_group {
                self.search.request_group(owner);
            } else {
                self.social.want_name(owner);
            }
        }
        let title = aurora_i18n::tr!("extra-offers-a-link", object_name = offer.object_name.clone());
        let (body, links) = self.link_offer_body(&offer);
        offer.notification = self.notifications.push(Kind::Url, title, body, Data::Url(url));
        for link in links {
            self.notifications.link_name(offer.notification, link.name, link.target);
        }
        // the offers answered or closed since are done with
        let open = &self.notifications.list;
        self.link_offers.retain(|o| open.iter().any(|n| n.id == o.notification));
        self.link_offers.push(offer);
    }

    /// The names of `who` arrived or changed (every name with `None`): the
    /// cards of their link offers are written again.
    pub fn refresh_link_offer_owners(&mut self, who: Option<&[Uuid]>) {
        let bodies: Vec<_> = self
            .link_offers
            .iter()
            .filter(|o| !o.owner.is_nil() && who.is_none_or(|who| who.contains(&o.owner)))
            .map(|o| (o.notification, self.link_offer_body(o)))
            .collect();
        for (id, (body, links)) in bodies {
            self.notifications.relabel(id, None, Some(body), links);
        }
    }

    /// The text of `offer`'s card and the names in it that open a window.
    /// An owner the simulator does not give (nil) has no line.
    fn link_offer_body(&self, offer: &LinkOffer) -> (String, Vec<NameLink>) {
        let mut links = Vec::new();
        let owner = if offer.owner.is_nil() {
            String::new()
        } else {
            let name = self.link_offer_owner(offer).unwrap_or_else(|| offer.owner.to_string());
            links.push(NameLink {
                name: name.clone(),
                target: if offer.owner_is_group {
                    NameTarget::Group(offer.owner)
                } else {
                    NameTarget::Avatar(offer.owner)
                },
            });
            name
        };
        if !offer.object_name.is_empty() && !offer.object.is_nil() {
            links.push(NameLink {
                name: offer.object_name.clone(),
                target: NameTarget::Object(offer.object),
            });
        }
        (dialog_names::owned(&owner, &offer.text), links)
    }

    /// The owner's complete name, on one line. RLVa's `@shownames` does not
    /// hide it: process_load_url has no RLVa test (`Kind::as_received`).
    fn link_offer_owner(&self, offer: &LinkOffer) -> Option<String> {
        let owner = &offer.owner;
        let name = if offer.owner_is_group {
            let ours = || self.groups.groups.iter().find(|g| g.id == *owner).map(|g| g.name.clone());
            self.search.groups.get(owner).map(|g| g.name.clone()).or_else(ours)
        } else {
            self.person_name_in(NameScope::Roster, owner)
        };
        name.map(|n| dialog_names::shown(&n).into_owned()).filter(|n| !n.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::avatar::AvatarLibrary;
    use crate::world::mutes::MuteType;
    use crate::world::notifications::Notification;
    use aurora_net::NetEvent;
    use std::sync::Arc;

    const KIOSK: Uuid = Uuid::from_u128(0x40D);
    const OWNER: Uuid = Uuid::from_u128(0x0E0E);
    const TEXT: &str = "Our shop\nhttps://example.invalid/";

    fn world() -> World {
        let mut world = World::new(Arc::new(AvatarLibrary::load()));
        world.agent_id = Uuid::from_u128(9);
        world.mutes.reset(world.agent_id);
        world
    }

    fn offer(object_name: &str, owner: Uuid, owner_is_group: bool) -> NetEvent {
        NetEvent::LoadUrl {
            object_name: object_name.into(),
            object_id: KIOSK,
            owner_id: owner,
            owner_is_group,
            message: "Our shop".into(),
            url: "https://example.invalid/".into(),
        }
    }

    fn named(who: Uuid, first: &str, last: &str) -> NetEvent {
        NetEvent::Names(vec![(who, first.into(), last.into())])
    }

    fn card(world: &World) -> &Notification {
        world.notifications.list.last().expect("link offer")
    }

    #[test]
    fn a_link_offer_names_its_owner_when_the_name_arrives() {
        let mut w = world();
        w.apply(offer("Kiosk", OWNER, false));
        assert_eq!(card(&w).body, dialog_names::owned(&OWNER.to_string(), TEXT));
        w.apply(named(Uuid::from_u128(0x77), "Someone", "Else"));
        assert_eq!(
            card(&w).body,
            dialog_names::owned(&OWNER.to_string(), TEXT),
            "another resident's name"
        );
        w.apply(named(OWNER, "Jane", "Example"));
        let n = card(&w);
        assert_eq!(n.title, aurora_i18n::tr!("extra-offers-a-link", object_name = "Kiosk".to_owned()));
        assert_eq!(n.body, dialog_names::owned("Jane Example", TEXT));
        assert!(n.name_links.contains(&NameLink {
            name: "Jane Example".into(),
            target: NameTarget::Avatar(OWNER),
        }));
        assert!(n.name_links.contains(&NameLink {
            name: "Kiosk".into(),
            target: NameTarget::Object(KIOSK),
        }));
    }

    #[test]
    fn a_link_offer_names_an_owner_already_known_at_once() {
        let mut w = world();
        w.apply(named(OWNER, "Jane", "Example"));
        w.apply(offer("Kiosk", OWNER, false));
        assert_eq!(card(&w).body, dialog_names::owned("Jane Example", TEXT));
    }

    #[test]
    fn a_link_offer_names_the_group_that_owns_its_object() {
        let mut w = world();
        w.apply(offer("Kiosk", OWNER, true));
        assert_eq!(card(&w).body, dialog_names::owned(&OWNER.to_string(), TEXT));
        w.apply(NetEvent::GroupProfile(Box::new(aurora_net::search::GroupProfile {
            id: OWNER,
            name: "Example Shops".into(),
            ..Default::default()
        })));
        let n = card(&w);
        assert_eq!(n.body, dialog_names::owned("Example Shops", TEXT));
        assert!(n.name_links.iter().any(|l| l.target == NameTarget::Group(OWNER)));
    }

    #[test]
    fn the_owner_has_a_line_of_its_own() {
        let mut w = world();
        w.apply(named(OWNER, "Jane", "Example"));
        for name in ["", "Kiosk", "A kiosk with a name as long as the simulator lets one be, 63 ch"] {
            w.apply(offer(name, OWNER, false));
            assert_eq!(card(&w).body, dialog_names::owned("Jane Example", TEXT), "{name:?}");
            assert!(!card(&w).title.contains("Jane Example"), "{name:?}");
        }
    }

    #[test]
    fn link_offers_follow_the_block_list_like_script_menus() {
        let mut w = world();
        w.block(OWNER, "Jane Example", MuteType::Agent).expect("blocked");
        w.notifications.list.clear();
        w.apply(offer("Kiosk", OWNER, false));
        assert!(w.notifications.list.is_empty(), "{:?}", w.notifications.list);
        w.apply(offer("Kiosk", Uuid::from_u128(0x77), false));
        assert_eq!(w.notifications.list.len(), 1, "someone else's still shows");
    }

    #[test]
    fn a_link_offer_answered_is_forgotten() {
        let mut w = world();
        w.apply(offer("Kiosk", OWNER, false));
        w.notifications.list.clear();
        w.apply(offer("Kiosk", OWNER, false));
        assert_eq!(w.link_offers.len(), 1);
    }
}
