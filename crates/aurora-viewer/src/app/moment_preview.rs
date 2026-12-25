//! Previews of the moments, from the Dev Toolbox (V1 to V6): a gift, a
//! teleport offer or request, an offer of friendship, as if someone had just
//! sent it. Drawn on this viewer only. What they show is made up here and is
//! no notification: there is nothing to answer, so no answer can be sent,
//! and the bell, the conversations and the inventory know nothing of it.

use super::App;
use crate::ui::friend_moment::Request;
use crate::ui::gift_moment::Gift;
use crate::ui::moment::known_name;
use crate::ui::teleport_moment::Offer;
use crate::world::names::NameScope;
use aurora_i18n::tr;
use uuid::Uuid;

/// Their numbers start here, far past those of the notifications.
const FIRST: u64 = 1 << 63;

/// The previews that wait for an answer.
#[derive(Default)]
pub(super) struct Previews {
    pub gifts: Vec<Gift>,
    pub teleports: Vec<Offer>,
    pub friends: Vec<Request>,
    made: u64,
    /// Their pictures, drawn here.
    pictures: Vec<(Uuid, egui::TextureHandle)>,
    /// Until when the Dev Toolbox leaves the view to them (seconds).
    aside: Option<f64>,
}

impl Previews {
    /// `shown`: a moment has the view, or its light is still there.
    fn keep_aside(&mut self, now: f64, shown: bool) -> bool {
        if shown {
            self.aside = self.aside.map(|_| now + 0.8);
        }
        self.aside.take_if(|until| now >= *until);
        self.aside.is_some()
    }

    fn id(&mut self) -> u64 {
        self.made += 1;
        FIRST + self.made
    }

    /// Whether `id` is a preview's: it is over then, and its answer goes
    /// nowhere.
    pub fn answered(&mut self, id: u64) -> bool {
        self.drop_if(|other| other == id);
        id >= FIRST
    }

    /// Forget those `over` says (put off for later: no bell keeps them).
    pub fn drop_if(&mut self, over: impl Fn(u64) -> bool) {
        self.gifts.retain(|g| !over(g.id));
        self.teleports.retain(|o| !over(o.id));
        self.friends.retain(|r| !over(r.id));
    }

    /// The session ends: nothing of it stays, its pictures' colours neither.
    pub fn clear(&mut self) {
        *self = Previews {
            made: self.made,
            ..Default::default()
        };
    }
}

impl App {
    /// The nearest avatar in view, ours left out, and those whose name RLVa
    /// hides (as `World::note_given`).
    pub(super) fn nearest_in_view(&self) -> Option<Uuid> {
        let (eye, forward) = (self.camera.position, self.camera.forward());
        let me = self.world.agent_id;
        self.world
            .objects
            .avatars()
            .filter(|(_, o)| o.full_id != me && self.world.rlva_shows_name(NameScope::World, o.full_id))
            .filter_map(|(_, o)| Some((o.full_id, crate::ui::context::avatar_position(&self.world, &o.full_id)?)))
            .filter(|(_, at)| (*at - eye).normalize_or_zero().dot(forward) > 0.7)
            .min_by(|a, b| a.1.distance(eye).total_cmp(&b.1.distance(eye)))
            .map(|(id, _)| id)
    }

    /// A tool of the Dev Toolbox: V1 a gift, V2 three, V3 a teleport offer,
    /// V4 a request, V5 an offer of friendship, V6 the light of a gift of
    /// ours. From (or to) the nearest avatar in view, else from ourselves.
    pub(super) fn preview_moment(&mut self, tool: &str) {
        log::info!("dev toolbox: preview {tool}, nothing is sent");
        let near = self.nearest_in_view();
        if tool == "V6" && near.is_none() {
            self.world.system_message(tr!("dev-toolbox-preview-nobody"));
            return;
        }
        // (time for the first to open)
        self.previews.aside = Some(self.egui_ctx.input(|i| i.time) + 1.5);
        if let Some(who) = near.filter(|_| tool == "V6") {
            return self.gift_moment.given(who, false);
        }
        let from = near.unwrap_or(self.world.agent_id);
        let name = known_name(&self.world, &from);
        match tool {
            "V1" => self.preview_gift(from, &name),
            "V2" => (0..3).for_each(|_| self.preview_gift(from, &name)),
            "V3" => self.preview_offer(from, name),
            "V4" => {
                let id = self.previews.id();
                let request = crate::ui::teleport_moment::request(&self.world, id, from, tr!("demo-can-i-join-you"));
                self.previews.teleports.push(request);
            }
            "V5" => {
                let request = Request {
                    id: self.previews.id(),
                    from,
                    known: name != "\u{2026}",
                    name,
                    pointed: true,
                    message: tr!("demo-friend-prompt-message").to_owned(),
                    joined: None,
                    near: Some(crate::ui::friend_moment::near(&self.world, &from)),
                };
                self.previews.friends.push(request);
            }
            _ => {}
        }
    }

    /// Each of the three in turn: they have their own colours.
    fn preview_gift(&mut self, from: Uuid, giver: &str) {
        let id = self.previews.id();
        let n = (id % 3) as usize;
        let picture = crate::demo::gift::picture(n);
        if !self.previews.pictures.iter().any(|(id, _)| *id == picture) {
            let (side, rgba) = crate::demo::gift::pixels(n);
            self.gift_moment.note_picture(picture, &rgba);
            self.keep_preview_picture(picture, [side, side], &rgba);
        }
        let name = [tr!("demo-gift-cardigan"), tr!("demo-gift-rings"), tr!("demo-gift-shorts")][n];
        self.previews.gifts.push(Gift {
            id,
            from,
            named: true,
            giver: giver.to_owned(),
            item: name.to_owned(),
            object: Uuid::nil(),
            picture: Some(picture),
            made_by: Some(giver.to_owned()),
            can: Some(format!("{}  \u{b7}  {}", tr!("common-copy"), tr!("common-modify"))),
        });
    }

    /// To where we are: accepted, it goes nowhere and welcomes us here.
    fn preview_offer(&mut self, from: Uuid, name: String) {
        let picture = crate::demo::TEX_SNAPSHOT;
        if !self.previews.pictures.iter().any(|(id, _)| *id == picture) {
            let (size, rgba) = crate::demo::teleport_offer::pixels(false);
            self.keep_preview_picture(picture, size, &rgba);
        }
        let hidden = self.world.rlva.has("showloc");
        let here = Some(self.world.region_name()).filter(|name| !hidden && !name.is_empty());
        let unnamed = if hidden {
            tr!("rlva-hidden-generic")
        } else {
            tr!("ui-teleport-moment-place")
        };
        let offer = Offer {
            id: self.previews.id(),
            from,
            name,
            pointed: true,
            place: here.clone().unwrap_or_else(|| unnamed.to_owned()),
            known: true,
            hidden,
            message: if hidden {
                String::new()
            } else {
                tr!("demo-come-see-the-lagoon-at-sunset").to_owned()
            },
            region: here,
            there: None,
            picture: (!hidden).then_some(picture),
            dest: String::new(),
            remote: false,
            grid: None,
            request: false,
        };
        self.previews.teleports.push(offer);
    }

    /// Whether the window of the Dev Toolbox leaves the view to a preview:
    /// it would hide it. It comes back once that is over, or when none could
    /// open (mouselook, do not disturb).
    pub(super) fn toolbox_aside(&mut self, now: f64) -> bool {
        let shown = self.gift_moment.active() || self.teleport_moment.active() || self.friend_moment.active();
        self.previews.keep_aside(now, shown)
    }

    fn keep_preview_picture(&mut self, id: Uuid, size: [usize; 2], rgba: &[u8]) {
        let image = egui::ColorImage::from_rgba_unmultiplied(size, rgba);
        let texture = self
            .egui_ctx
            .load_texture(format!("moment-preview-{id}"), image, egui::TextureOptions::LINEAR);
        self.previews.pictures.push((id, texture));
    }

    /// Their pictures are where the moments look for those of the grid: they
    /// are put back when that store drops them, and never asked for.
    pub(super) fn show_preview_pictures(&mut self) {
        for (id, texture) in &self.previews.pictures {
            self.ui_images.entry(*id).or_insert_with(|| texture.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::notifications::{Notifications, Response};

    fn gift(id: u64) -> Gift {
        Gift {
            id,
            from: Uuid::from_u128(1),
            named: true,
            giver: "Nova".into(),
            item: "Cardigan".into(),
            object: Uuid::nil(),
            picture: None,
            made_by: None,
            can: None,
        }
    }

    #[test]
    fn the_answer_to_a_preview_goes_nowhere_and_a_real_one_does_not_stop_here() {
        let mut previews = Previews::default();
        let (first, second) = (previews.id(), previews.id());
        previews.gifts = vec![gift(first), gift(second)];
        assert!(first != second && previews.answered(first));
        assert_eq!(previews.gifts.iter().map(|g| g.id).collect::<Vec<_>>(), [second]);
        // (pressed twice)
        assert!(previews.answered(first));
        // a notification's
        assert!(!previews.answered(1) && previews.gifts.len() == 1);
        // even past this, no notification has its number: nothing to send
        let mut list = Notifications::default();
        for answer in [Response::Accept, Response::Decline, Response::Dismiss] {
            let (sent, url) = list.respond(second, answer, |_| Uuid::nil(), Uuid::nil());
            assert!(sent.is_empty() && url.is_none());
        }
        let made = previews.made;
        previews.aside = Some(9.0);
        previews.clear();
        assert!(previews.gifts.is_empty() && previews.aside.is_none() && previews.pictures.is_empty());
        // (their numbers are not used again)
        assert_eq!(previews.made, made);
    }

    #[test]
    fn the_toolbox_comes_back_after_a_preview_or_when_none_opens() {
        let mut previews = Previews::default();
        // (a real gift does not move it)
        assert!(!previews.keep_aside(1.0, true));
        previews.aside = Some(3.0);
        assert!(previews.keep_aside(2.0, false) && !previews.keep_aside(3.0, false));
        previews.aside = Some(3.0);
        assert!(previews.keep_aside(20.0, true) && previews.keep_aside(20.7, false));
        assert!(!previews.keep_aside(20.9, false) && !previews.keep_aside(21.0, true));
    }
}
