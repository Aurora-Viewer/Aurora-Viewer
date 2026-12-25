//! Friendship offers still waiting when the user quits or logs out: an
//! Aurora addition. An offer still waiting is kept on this computer and
//! shown again at the next login (`world/friend_offers.rs`), but the
//! resident waits meanwhile. Before a quit, a logout or a restart goes
//! ahead, this dialog names
//! the residents waiting for an answer: "Answer now" stays in world with
//! the notification centre open (Escape or the backdrop just stays, the exit
//! cancelled), "Quit anyway" / "Log out anyway" goes on
//! with the same exit (its restart included). An unattended quit (away for
//! too long) does not ask.

use super::exit::Action;
use super::widgets::{self, ActionKind, action_button};
use crate::theme::Palette;
use egui::{RichText, Vec2};

/// An exit held back by the dialog, to go on with as it was asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Held {
    pub action: Action,
    /// The restart that quit would have done (after an update of the DLSS
    /// files, a change of graphics) and the VR start that follows it.
    pub restart: bool,
    pub restart_into_vr: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// Stay: the offers are answered first.
    Answer,
    /// Escape or the backdrop: stay, the exit cancelled, nothing else.
    Stay,
    /// Go on with the exit: the offers come back at the next login.
    Leave(Held),
}

#[derive(Default)]
pub struct FriendExit {
    held: Option<Held>,
    /// The next exit goes ahead without asking (the user chose to leave,
    /// or nobody is there to answer).
    pass: bool,
    /// The next frame answers as "Answer now" (AURORA_DEMO_EXIT).
    answer_next: bool,
}

impl FriendExit {
    /// Whether an exit asked now must wait for the dialog: some offers are
    /// waiting and the next exit was not let through. Taking the decision
    /// clears the pass, so a later exit asks again.
    pub fn holds(&mut self, action: Action, waiting: usize) -> bool {
        let pass = std::mem::take(&mut self.pass);
        action != Action::Cancel && waiting > 0 && !pass
    }

    /// Whether `holds` would hold this exit, without using up the pass
    /// given by "Quit anyway" / "Log out anyway".
    pub fn would_hold(&self, action: Action, waiting: usize) -> bool {
        action != Action::Cancel && waiting > 0 && !self.pass
    }

    /// An exit went ahead without asking `holds`: the pass it did not use
    /// is dropped, so the next exit asks again.
    pub fn clear_pass(&mut self) {
        self.pass = false;
    }

    pub fn hold(&mut self, held: Held) {
        self.held = Some(held);
    }

    /// The next exit goes ahead without the dialog.
    pub fn let_through(&mut self) {
        self.pass = true;
    }

    pub fn open(&self) -> bool {
        self.held.is_some()
    }

    /// The session ended under the dialog (a lost connection): the exit it
    /// held is dropped, not taken, and the offers were already kept. The
    /// exit is given back, so its restart can wait for a later quit.
    pub fn cancel(&mut self) -> Option<Held> {
        self.held.take()
    }

    /// The dialog answers "Answer now" at its next frame, as its button
    /// would (the demo, AURORA_DEMO_EXIT=mouselook-answer).
    pub fn answer_next(&mut self) {
        self.answer_next = true;
    }

    /// The dialog, over everything, naming `names`.
    pub fn show(&mut self, ctx: &egui::Context, p: &Palette, names: &[String]) -> Option<Choice> {
        let held = self.held?;
        if names.is_empty() {
            // answered meanwhile (from a card, the bell): nothing holds the
            // exit any more
            self.held = None;
            self.pass = true;
            return Some(Choice::Leave(held));
        }
        let mut choice = None;
        let modal = widgets::Modal::new(egui::Id::unique("friend_exit")).show(ctx, |ui| {
            let width = (ctx.content_rect().width() - 80.0).clamp(260.0, 440.0);
            ui.set_width(width);
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 10.0);
            ui.horizontal_top(|ui| {
                widgets::glyph(ui, "heart-handshake", p.violet_light, 20.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(aurora_i18n::tr!("friend-exit-title", count = names.len()))
                            .size(17.0)
                            .strong()
                            .color(p.ink),
                    )
                    .wrap(),
                );
            });
            ui.add(
                egui::Label::new(
                    RichText::new(aurora_i18n::tr!("friend-exit-body-kept", count = names.len()))
                        .size(13.0)
                        .color(p.muted),
                )
                .wrap(),
            );
            crate::ui::scroll_area::ScrollArea::vertical()
                .max_height(140.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for name in names {
                        ui.horizontal(|ui| {
                            widgets::glyph(ui, "user-filled", p.muted, 14.0);
                            ui.add(egui::Label::new(RichText::new(name).size(13.0).strong().color(p.ink)).wrap());
                        });
                    }
                });
            ui.add_space(4.0);
            let leave = match held.action {
                Action::Logout => (aurora_i18n::tr!("friend-exit-logout-anyway"), "logout"),
                _ => (aurora_i18n::tr!("friend-exit-quit-anyway"), "power"),
            };
            let answer = aurora_i18n::tr!("friend-exit-answer");
            let widest = [("user-check", answer), (leave.1, leave.0)]
                .into_iter()
                .map(|(icon, label)| widgets::action_button_fit(ui, icon, label))
                .fold(0.0_f32, f32::max);
            let half = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
            let size = Vec2::new(if widest <= half { half } else { ui.available_width() }, 32.0);
            let buttons = |ui: &mut egui::Ui| {
                if action_button(ui, p, "user-check", answer, ActionKind::Primary, size).clicked() {
                    choice = Some(Choice::Answer);
                }
                if action_button(ui, p, leave.1, leave.0, ActionKind::Danger, size).clicked() {
                    choice = Some(Choice::Leave(held));
                }
            };
            if widest <= half {
                ui.horizontal_top(buttons);
            } else {
                ui.vertical(buttons);
            }
        });
        // the backdrop or Escape: stay, never the destructive answer
        if choice.is_none() && std::mem::take(&mut self.answer_next) {
            choice = Some(Choice::Answer);
        }
        if choice.is_none() && modal.should_close() {
            choice = Some(Choice::Stay);
        }
        match choice {
            Some(Choice::Leave(_)) => {
                self.held = None;
                self.pass = true;
            }
            Some(Choice::Answer | Choice::Stay) => self.held = None,
            None => {}
        }
        choice
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const QUIT: Held = Held {
        action: Action::Quit,
        restart: true,
        restart_into_vr: false,
    };

    /// An exit with offers waiting is held once; the user's "leave" lets the
    /// next one through, and only that one.
    #[test]
    fn an_exit_with_offers_waiting_is_held_until_the_user_leaves() {
        let mut f = FriendExit::default();
        assert!(!f.holds(Action::Quit, 0));
        assert!(!f.holds(Action::Cancel, 2));
        assert!(f.holds(Action::Logout, 1));
        f.let_through();
        // asking does not use up the pass; holding does
        assert!(!f.would_hold(Action::Quit, 1));
        assert!(!f.would_hold(Action::Quit, 1));
        assert!(!f.holds(Action::Quit, 1));
        assert!(f.would_hold(Action::Quit, 1));
        assert!(f.holds(Action::Quit, 1));
        // an exit that went ahead without `holds` drops the pass too
        f.let_through();
        f.clear_pass();
        assert!(f.would_hold(Action::Logout, 1));
    }

    /// A session ended under the dialog gives its held exit back: nothing is
    /// shown any more, and nothing leaves.
    #[test]
    fn a_cancelled_dialog_drops_the_held_exit() {
        let ctx = egui::Context::default();
        let mut f = FriendExit::default();
        f.hold(QUIT);
        assert!(f.open());
        // the exit comes back to its caller, its restart included
        assert_eq!(f.cancel(), Some(QUIT));
        assert!(!f.open());
        assert_eq!(f.cancel(), None);
        let (choice, _) = frame(&ctx, &mut f, &[], Vec::new());
        assert!(choice.is_none());
    }

    fn frame(ctx: &egui::Context, f: &mut FriendExit, names: &[String], events: Vec<egui::Event>) -> (Option<Choice>, egui::FullOutput) {
        let p = crate::theme::Theme::default().palette();
        let mut choice = None;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 600.0))),
                events,
                ..Default::default()
            },
            |ui| choice = f.show(ui.ctx(), &p, names),
        );
        output.textures_delta.clear();
        (choice, output)
    }

    fn click(ctx: &egui::Context, f: &mut FriendExit, names: &[String], label: &str) -> Option<Choice> {
        let (_, output) = frame(ctx, f, names, vec![]);
        let pos = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos + t.galley.size() * 0.5),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label} shown"));
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(ctx, f, names, vec![egui::Event::PointerMoved(pos)]);
        frame(ctx, f, names, vec![button(true)]);
        frame(ctx, f, names, vec![button(false)]).0
    }

    /// The dialog names who waits; "Answer now" stays, "Quit anyway" goes
    /// on with the exit as it was asked, its restart included.
    #[test]
    fn the_dialog_answers_or_leaves_with_the_held_exit() {
        let names = vec!["Jin Ichibara".to_owned()];
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let mut f = FriendExit::default();
        f.hold(QUIT);
        // (the modal takes a few frames to size itself)
        let mut output = frame(&ctx, &mut f, &names, vec![]).1;
        for _ in 0..3 {
            output = frame(&ctx, &mut f, &names, vec![]).1;
        }
        let texts: Vec<String> = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        assert!(texts.iter().any(|t| t == "Jin Ichibara"), "{texts:?}");
        assert_eq!(
            click(&ctx, &mut f, &names, aurora_i18n::tr!("friend-exit-answer")),
            Some(Choice::Answer)
        );
        assert!(!f.open());
        assert!(f.holds(Action::Quit, 1), "staying lets nothing through");
        f.hold(QUIT);
        assert_eq!(
            click(&ctx, &mut f, &names, aurora_i18n::tr!("friend-exit-quit-anyway")),
            Some(Choice::Leave(QUIT))
        );
        assert!(!f.holds(Action::Quit, 1), "the exit goes on");
    }

    /// Escape and a click beside the dialog stay in world, the exit
    /// cancelled: not "Answer now".
    #[test]
    fn escape_and_the_backdrop_only_stay() {
        let names = vec!["Jin Ichibara".to_owned()];
        let button = |pressed| egui::Event::PointerButton {
            pos: egui::pos2(5.0, 5.0),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let escape = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let ways = [
            vec![vec![escape]],
            vec![
                vec![egui::Event::PointerMoved(egui::pos2(5.0, 5.0))],
                vec![button(true)],
                vec![button(false)],
            ],
        ];
        for way in ways {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            let mut f = FriendExit::default();
            f.hold(QUIT);
            for _ in 0..4 {
                assert_eq!(frame(&ctx, &mut f, &names, vec![]).0, None);
            }
            let mut choice = None;
            for events in way {
                choice = choice.or(frame(&ctx, &mut f, &names, events).0);
            }
            assert_eq!(choice, Some(Choice::Stay));
            assert!(!f.open());
            assert!(f.holds(Action::Quit, 1), "staying lets nothing through");
        }
    }

    /// Offers answered while the dialog is up: the exit goes on by itself.
    #[test]
    fn offers_answered_meanwhile_let_the_exit_go_on() {
        let ctx = egui::Context::default();
        let mut f = FriendExit::default();
        f.hold(QUIT);
        assert_eq!(frame(&ctx, &mut f, &[], vec![]).0, Some(Choice::Leave(QUIT)));
    }
}
