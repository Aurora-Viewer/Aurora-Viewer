//! The end of Quick Find's timers (`ui/command_search/timer.rs`): a notice
//! under the bell, a sound, and the system's own notification when the
//! viewer is behind and Preferences allow those.

use super::{App, Screen};
use crate::ui_sound::UiSound;
use crate::world::attention::{Cause, Notice, Open};
use crate::world::notifications::{Data, Kind};
use std::time::Instant;

impl App {
    /// On every frame, whatever is on screen: the interface hidden,
    /// mouselook, a teleport, the login screen or a minimised window. The
    /// notice and the sound of one that ends out of the world wait for it.
    /// After the network's events: a logout empties the world, and a notice
    /// given to it earlier in that frame would be gone unheard.
    pub(super) fn end_timers(&mut self, now: Instant) {
        let in_world = matches!(self.screen, Screen::World);
        for timer in self.command_search.timers.ended(now) {
            log::info!("timer ended");
            let (title, body) = timer.told();
            let told = Notice {
                title: title.clone(),
                body: body.clone(),
                open: if in_world { Open::Notifications } else { Open::Window },
            };
            self.tell_system(Cause::Notice, told);
            self.command_search.timers.untold.push((title, body));
        }
        if in_world {
            for (title, body) in std::mem::take(&mut self.command_search.timers.untold) {
                self.world.notifications.push(Kind::Info, title, body, Data::Timer);
                self.world.ui_sounds.push(UiSound::TimerEnded);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    /// A logout among a frame's events takes the world's notices and sounds
    /// with it: the timer that ends in that frame waits for the next session
    /// (`Timers::untold`), so it ends after them, and before the sounds play.
    #[test]
    fn a_timer_that_ends_as_the_session_does_is_told_in_the_next() {
        let app = include_str!("../app.rs").replace("\r\n", "\n");
        let at = |call: &str| {
            let found: Vec<usize> = app.match_indices(call).map(|(at, _)| at).collect();
            assert_eq!(found.len(), 1, "{call}");
            found[0]
        };
        let events = at("self.pump_network_events(t_ev);");
        let timers = at("self.end_timers(");
        assert!(events < timers, "after the events");
        assert!(timers < at("self.update_sounds();"), "before the sounds");
    }
}
