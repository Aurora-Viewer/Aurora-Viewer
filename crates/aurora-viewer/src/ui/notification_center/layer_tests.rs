//! Where the notification cards stand among the windows, in both interface
//! styles (#7371): they show in front, the window clicked after that covers
//! them, a new scripted object's window brings them back and another card
//! does not.

use super::*;
use crate::ui::icons::Icons;
use crate::ui::notifications::{self, NotifUi, ToastEnv};
use crate::world::notifications::{Data, Kind, Notifications};
use egui::{Id, LayerId, Order, Pos2, Rect, Vec2};

/// Frames of one style's notifications over a 1280 × 720 room with one window.
struct Room {
    legacy: bool,
    ctx: egui::Context,
    list: Notifications,
    notif: NotifUi,
    history: History,
    emoji: crate::ui::emoji::Emoji,
    world: World,
    time: f64,
    /// Seconds from one frame to the next.
    step: f64,
    window: Option<Rect>,
    /// An island of the bars.
    island: Option<Rect>,
    /// Do not disturb.
    dnd: bool,
}

impl Room {
    fn new(legacy: bool) -> Self {
        Self {
            legacy,
            ctx: egui::Context::default(),
            list: Notifications::default(),
            notif: NotifUi::default(),
            history: Default::default(),
            emoji: crate::ui::emoji::Emoji::load(),
            world: World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load())),
            time: 0.0,
            // apart enough that two clicks are never a double click
            step: 0.5,
            window: None,
            island: None,
            dnd: false,
        }
    }

    fn frame(&mut self, events: Vec<egui::Event>) {
        let p = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let pics = std::collections::HashMap::new();
        self.time += self.step;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0))),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let mut out = self.ctx.run_ui(input, |ui| {
            if let Some(rect) = self.window {
                egui::Area::new(Id::unique("test window"))
                    .fixed_pos(rect.min)
                    .constrain(false)
                    .show(ui.ctx(), |ui| {
                        ui.allocate_exact_size(rect.size(), egui::Sense::click());
                    });
            }
            if let Some(rect) = self.island {
                crate::ui::bars::islands::area(ui.ctx(), &p, "test", rect, |ui| {
                    ui.allocate_exact_size(rect.size(), egui::Sense::click());
                });
            }
            self.notif.bell = Some(Rect::from_min_size(Pos2::new(1236.0, 8.0), Vec2::splat(36.0)));
            let mut env = ToastEnv {
                pics: &pics,
                images: &std::collections::HashMap::new(),
                emoji: &mut self.emoji,
                hidden: false,
                scripts_in_view: false,
                message_seconds: 600.0,
                tip_seconds: 600.0,
                restart: None,
                presence_at: Default::default(),
                classic_bars: self.legacy,
                toast_gap: crate::settings::TOAST_GAP,
            };
            let show = if self.legacy { notifications::show } else { super::show };
            show(
                ui.ctx(),
                &p,
                &icons,
                &self.world,
                &mut self.list,
                &mut self.history,
                &mut self.notif,
                &mut env,
                self.dnd,
            );
        });
        out.textures_delta.clear();
    }

    /// A few frames: sizing passes, then the unroll.
    fn settle(&mut self) {
        for _ in 0..4 {
            self.frame(Vec::new());
        }
    }

    fn click(&mut self, pos: Pos2) {
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        self.frame(vec![egui::Event::PointerMoved(pos), button(true)]);
        self.frame(vec![button(false)]);
        self.settle();
    }

    /// A scripted object's text box: it stays until answered.
    fn script_asks(&mut self) {
        let data = Data::TextBox {
            sender: ([127, 0, 0, 1], 13000).into(),
            object: uuid::Uuid::from_u128(9),
            channel: -6,
        };
        self.list.push(Kind::Script, "Sign", "Your name?", data);
        self.settle();
    }

    fn cards_area(&self) -> Id {
        Id::unique(if self.legacy {
            "notification_toasts"
        } else {
            "notification_center"
        })
    }

    fn cards(&self) -> Rect {
        self.ctx.memory(|m| m.area_rect(self.cards_area())).expect("the cards are shown")
    }

    /// What is in front at `pos`.
    fn front(&self, pos: Pos2) -> Id {
        self.ctx.memory(|m| m.layer_id_at(pos)).expect("something is there").id
    }
}

#[test]
fn a_clicked_window_covers_the_cards_until_a_script_asks_again() {
    for legacy in [false, true] {
        let mut room = Room::new(legacy);
        let window = LayerId::new(Order::Middle, Id::unique("test window"));
        room.window = Some(Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::splat(50.0)));
        room.settle();
        room.script_asks();
        let cards = room.cards();
        // the window now reaches under the left half of the cards
        room.window = Some(Rect::from_min_max(
            Pos2::new(cards.left() - 200.0, cards.top()),
            Pos2::new(cards.center().x, cards.bottom() + 150.0),
        ));
        room.settle();
        let shared = Pos2::new(cards.left() + 4.0, cards.bottom() - 2.0);
        let beside = Pos2::new(cards.left() - 100.0, cards.top() + 40.0);
        let area = room.cards_area();
        assert_eq!(room.front(shared), area, "legacy {legacy}: the arrival is in front");
        assert_eq!(notifications::top_window_layer(&room.ctx), Some(window), "legacy {legacy}");

        room.click(beside);
        assert_eq!(room.front(shared), window.id, "legacy {legacy}: the clicked window covers them");
        assert_eq!(room.cards(), cards, "legacy {legacy}: they stay out, behind");

        // a click on what still shows of a card brings the cards back
        room.click(Pos2::new(cards.right() - 2.0, cards.bottom() - 2.0));
        assert_eq!(room.front(shared), area, "legacy {legacy}");

        room.click(beside);
        assert_eq!(room.front(shared), window.id, "legacy {legacy}");
        room.list.push(Kind::Info, "Tip", "A short line", Data::None);
        room.settle();
        assert_eq!(room.front(shared), window.id, "legacy {legacy}: another card stays behind");
        room.script_asks();
        assert_eq!(room.front(shared), area, "legacy {legacy}: a new script prompt is in front");
        assert_eq!(notifications::top_window_layer(&room.ctx), Some(window), "legacy {legacy}");

        // the list the user opens stays over the windows
        room.click(beside);
        room.notif.open = true;
        room.settle();
        let list = Id::unique(if legacy { "notification_list" } else { "notification_center" });
        let drawn = room.ctx.memory(|m| m.area_rect(list)).expect("the list is shown");
        room.window = Some(drawn);
        room.settle();
        assert_eq!(room.front(drawn.center()), list, "legacy {legacy}");
    }
}

/// An island of the bars that comes up where the cards are (the
/// conversations' thumbnails in a narrow window) goes under them, and a
/// window clicked over them stays over them.
#[test]
fn the_cards_stay_over_the_islands_and_under_the_window_clicked() {
    for legacy in [false, true] {
        let mut room = Room::new(legacy);
        let window = Id::unique("test window");
        room.window = Some(Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::splat(50.0)));
        room.settle();
        room.script_asks();
        let cards = room.cards();
        let on_island = Pos2::new(cards.right() - 20.0, cards.top() + 4.0);
        room.island = Some(Rect::from_min_size(
            cards.min + Vec2::new(cards.width() - 60.0, -10.0),
            Vec2::new(60.0, 30.0),
        ));
        room.settle();
        let area = room.cards_area();
        assert_eq!(room.front(on_island), area, "legacy {legacy}");

        // a window over them, then an island that comes up anew
        room.window = Some(Rect::from_min_max(
            Pos2::new(cards.left() - 200.0, cards.top()),
            Pos2::new(cards.center().x, cards.bottom() + 150.0),
        ));
        room.settle();
        let shared = Pos2::new(cards.left() + 4.0, cards.bottom() - 2.0);
        room.click(Pos2::new(cards.left() - 100.0, cards.top() + 40.0));
        let island = room.island.take();
        room.settle();
        room.island = island;
        room.settle();
        assert_eq!(room.front(on_island), area, "legacy {legacy}");
        assert_eq!(room.front(shared), window, "legacy {legacy}: the window stays over the cards");
    }
}

/// The window pressed in the very frame where the cards are raised over an
/// island still ends up over them.
#[test]
fn a_window_pressed_as_an_island_comes_up_still_covers_the_cards() {
    for legacy in [false, true] {
        let mut room = Room::new(legacy);
        let window = Id::unique("test window");
        room.window = Some(Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::splat(50.0)));
        room.settle();
        room.script_asks();
        let cards = room.cards();
        room.window = Some(Rect::from_min_max(
            Pos2::new(cards.left() - 200.0, cards.top()),
            Pos2::new(cards.center().x, cards.bottom() + 150.0),
        ));
        room.settle();
        let shared = Pos2::new(cards.left() + 4.0, cards.bottom() - 2.0);
        assert_eq!(room.front(shared), room.cards_area(), "legacy {legacy}");

        // the island's first frame puts it over the cards, the press follows
        room.island = Some(Rect::from_min_size(
            cards.min + Vec2::new(cards.width() - 60.0, -10.0),
            Vec2::new(60.0, 30.0),
        ));
        room.frame(Vec::new());
        room.click(Pos2::new(cards.left() - 100.0, cards.top() + 40.0));
        assert_eq!(room.front(shared), window, "legacy {legacy}: the pressed window covers them");
        let on_island = Pos2::new(cards.right() - 20.0, cards.top() + 4.0);
        assert_eq!(room.front(on_island), room.cards_area(), "legacy {legacy}");
    }
}

/// A scripted object's window brings the cards back when it can be seen: in
/// do not disturb a web link offer waits, and comes forward once that ends.
#[test]
fn a_prompt_held_by_do_not_disturb_comes_forward_when_it_shows() {
    for legacy in [false, true] {
        let mut room = Room::new(legacy);
        let window = Id::unique("test window");
        room.window = Some(Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::splat(50.0)));
        room.settle();
        room.script_asks();
        let cards = room.cards();
        room.window = Some(Rect::from_min_max(
            Pos2::new(cards.left() - 200.0, cards.top()),
            Pos2::new(cards.center().x, cards.bottom() + 150.0),
        ));
        room.settle();
        room.click(Pos2::new(cards.left() - 100.0, cards.top() + 40.0));
        let shared = Pos2::new(cards.left() + 4.0, cards.bottom() - 2.0);

        room.dnd = true;
        room.settle();
        room.list
            .push(Kind::Url, "Sign", "A page", Data::Url("https://example.com/".into()));
        room.settle();
        assert_eq!(room.front(shared), window, "legacy {legacy}: nothing new shows");

        room.dnd = false;
        room.settle();
        assert_eq!(room.front(shared), room.cards_area(), "legacy {legacy}: it shows, in front");
    }
}

/// The pointer on a window in front of a card is not on the card: its time
/// runs on.
#[test]
fn a_covered_card_does_not_wait_for_the_pointer() {
    let mut room = Room::new(false);
    // well within the card's few seconds (SHOW_INFO)
    room.step = 0.1;
    // open before the card: the arrival comes over it
    room.window = Some(Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::splat(50.0)));
    room.settle();
    room.list.push(Kind::Info, "Tip", "A short line", Data::None);
    room.settle();
    let cards = room.cards();
    room.window = Some(Rect::from_min_max(
        Pos2::new(cards.left() - 200.0, cards.top()),
        Pos2::new(cards.center().x, cards.bottom() + 150.0),
    ));
    room.settle();
    let left = |room: &Room| room.notif.center.peek[0].left;
    let on = |room: &mut Room, pos: Pos2| {
        room.frame(vec![egui::Event::PointerMoved(pos)]);
        room.settle();
    };
    let shared = Pos2::new(cards.left() + 4.0, cards.center().y);
    on(&mut room, shared);
    let before = left(&room);
    on(&mut room, shared);
    assert_eq!(left(&room), before, "on the card in front: it waits");

    room.click(Pos2::new(cards.left() - 100.0, cards.top() + 40.0));
    on(&mut room, shared);
    let before = left(&room);
    on(&mut room, shared);
    assert!(left(&room) < before, "on the window over it: its time runs");
}
