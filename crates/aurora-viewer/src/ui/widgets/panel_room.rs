//! The room a window takes for a panel opened in it (the members beside a
//! group chat, #7354): the window widens by what the panel lacks, from the
//! size the user gave it, and gives that width back when the panel closes.
//! What it took is kept with the layout, so a window left wide is brought
//! back at the next launch, where the panel starts closed, and a group of
//! windows remembers the user's width (`cascade::shown`). A window has a
//! size inside the viewer and another outside it, and owes each apart.

use super::{OUTSIDE_SIZE, floater_expanded_size, floater_minimized, floater_outside, place_floater, size_floater};
use egui::{Id, Rect, Vec2};

/// How much narrower than what the panel gave it the window may be and
/// still owe that width: past it, the user chose another width and the
/// window keeps it. The members' panel stays as long (the margin of
/// `chat::workspace`).
const SLACK: f32 = 40.0;

/// What a window took for its panel.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Room {
    /// Its width before, the user's.
    own: f32,
    /// Its width with the panel.
    wide: f32,
    /// Its left edge once widened, and how far left it moved to stay in the
    /// work area.
    left: f32,
    shift: f32,
}

impl Room {
    /// The user's width of a window now `width` wide: the very one it had,
    /// or, resized since, its width less what the panel added. None when it
    /// owes nothing any more.
    fn own_width(self, width: f32) -> Option<f32> {
        if (width - self.wide).abs() <= 1.0 {
            Some(self.own)
        } else {
            (width >= self.wide - SLACK).then_some(width - (self.wide - self.own))
        }
    }
}

fn key(window: Id, outside: bool) -> Id {
    window.with(if outside { "panel_room_outside" } else { "panel_room" })
}

/// Widen the floater `id` by `extra` from the size it has, moved left only
/// by what would leave the work area. In a work area too narrow for all of
/// it, the window takes what there is.
pub(crate) fn take(ctx: &egui::Context, id: &str, extra: f32) {
    let window = Id::unique(id);
    let outside = floater_outside(ctx, window);
    // (it takes no size of ours, and has the whole screen)
    if outside && crate::outside::maximized(ctx, window) {
        return;
    }
    ctx.data_mut(|d| forget(d, window, outside));
    let Some(size) = floater_expanded_size(ctx, id) else {
        return;
    };
    let room = if outside {
        // (the system places it; its screen may cut the width: `fitted`)
        let wide = size.x + extra;
        size_floater(ctx, id, Vec2::new(wide, size.y));
        Room {
            own: size.x,
            wide,
            left: 0.0,
            shift: 0.0,
        }
    } else {
        let Some(rect) = ctx.memory(|m| m.area_rect(window)) else {
            return;
        };
        let work = crate::ui::layout::work_area(ctx);
        let wide = (size.x + extra).min(work.width()).max(size.x);
        let left = rect.left().min(work.right() - wide);
        if wide > size.x {
            place_floater(ctx, id, egui::pos2(left, rect.top()), Vec2::new(wide, size.y));
        }
        Room {
            own: size.x,
            wide,
            left,
            shift: rect.left() - left,
        }
    };
    if room.wide > room.own {
        ctx.data_mut(|d| d.insert_persisted(key(window, outside), room));
    }
}

/// The window `window` opens outside: for the first time, at the size it has
/// inside, and so with what its panel took there.
pub(super) fn opens_outside(ctx: &egui::Context, window: Id) {
    ctx.data_mut(|d| {
        if d.get_persisted::<Vec2>(window.with(OUTSIDE_SIZE)).is_none() {
            forget(d, window, true);
            if let Some(room) = d.get_persisted::<Room>(key(window, false)) {
                d.insert_persisted(key(window, true), room);
            }
        }
    });
}

/// The screen of the window outside `window` leaves it only `wide` of the
/// width it asked for: it owes no more than that.
pub(crate) fn fitted(ctx: &egui::Context, window: Id, wide: f32) {
    ctx.data_mut(|d| {
        let Some(room) = d.get_persisted::<Room>(key(window, true)) else {
            return;
        };
        if wide > room.own {
            d.insert_persisted(
                key(window, true),
                Room {
                    wide: wide.min(room.wide),
                    ..room
                },
            );
        } else {
            forget(d, window, true);
        }
    });
}

/// The floater `id` still has width it took for its panel.
pub(crate) fn taken(ctx: &egui::Context, id: &str) -> bool {
    let window = Id::unique(id);
    let key = key(window, floater_outside(ctx, window));
    ctx.data_mut(|d| d.get_persisted::<Room>(key)).is_some()
}

/// The panel closed: the floater `id` gives back what it took; false when
/// its size stays. A window not measured yet, minimized (sizing it would
/// expand it), just expanded (still measured as its title bar) or maximized
/// outside, gives it back later: call it as long as the panel is closed.
pub(crate) fn give_back(ctx: &egui::Context, id: &str) -> bool {
    let window = Id::unique(id);
    let outside = floater_outside(ctx, window);
    let Some(room) = ctx.data_mut(|d| d.get_persisted::<Room>(key(window, outside))) else {
        return false;
    };
    if outside && crate::outside::maximized(ctx, window) {
        return false;
    }
    let rect = ctx.memory(|m| m.area_rect(window));
    let resizing = ctx.data(|d| d.get_temp::<bool>(window.with("restore_size"))).unwrap_or(false);
    if !outside && (rect.is_none() || resizing || floater_minimized(ctx, id)) {
        return false;
    }
    let Some(size) = floater_expanded_size(ctx, id) else {
        return false;
    };
    ctx.data_mut(|d| forget(d, window, outside));
    let Some(own) = room.own_width(size.x) else {
        return false;
    };
    match rect.filter(|_| !outside) {
        Some(rect) => {
            // where it stood; moved since, it stays within what it covered
            let moved = (rect.left() - room.left).abs() > 1.0;
            let shift = if moved { room.shift.min(size.x - own) } else { room.shift };
            place_floater(ctx, id, egui::pos2(rect.left() + shift, rect.top()), Vec2::new(own, size.y));
        }
        None => size_floater(ctx, id, Vec2::new(own, size.y)),
    }
    true
}

/// The window owes nothing inside, or outside: it is new there, or back to
/// its default size.
pub(super) fn forget(data: &mut egui::util::IdTypeMap, window: Id, outside: bool) {
    data.remove::<Room>(key(window, outside));
}

/// The rect of the window inside as the user left it, without what its panel took:
/// the one its group remembers.
pub(super) fn own_rect(data: &mut egui::util::IdTypeMap, window: Id, rect: Rect) -> Rect {
    let Some((room, own)) = data
        .get_persisted::<Room>(key(window, false))
        .and_then(|room| Some((room, room.own_width(rect.width())?)))
    else {
        return rect;
    };
    let shift = room.shift.min(rect.width() - own);
    Rect::from_min_size(rect.min + Vec2::new(shift, 0.0), Vec2::new(own, rect.height()))
}

#[cfg(test)]
mod tests {
    use super::{OUTSIDE_SIZE, Room, fitted, give_back, key, opens_outside, take, taken};

    /// A window outside on a small screen gives back to the very width it
    /// had, whatever the screen cut.
    #[test]
    fn a_width_cut_by_the_screen_is_the_one_owed() {
        let ctx = egui::Context::default();
        let window = egui::Id::unique("w");
        let room = Room {
            own: 1200.0,
            wide: 1303.0,
            left: 0.0,
            shift: 0.0,
        };
        ctx.data_mut(|d| d.insert_persisted(key(window, true), room));
        fitted(&ctx, window, 1280.0);
        let kept = ctx.data_mut(|d| d.get_persisted::<Room>(key(window, true)));
        assert_eq!(kept.and_then(|room| room.own_width(1280.0)), Some(1200.0));
        // nothing gained: nothing owed
        fitted(&ctx, window, 1200.0);
        assert!(ctx.data_mut(|d| d.get_persisted::<Room>(key(window, true))).is_none());
    }

    /// The window "w", inside the viewer or outside it.
    fn go(ctx: &egui::Context, outside: bool) {
        let window = egui::Id::unique("w");
        crate::outside::want(ctx, window, outside);
        crate::outside::set_native(ctx, window, outside);
    }

    fn sized_outside(ctx: &egui::Context, width: f32) {
        let key = egui::Id::unique("w").with(OUTSIDE_SIZE);
        ctx.data_mut(|d| d.insert_persisted(key, egui::vec2(width, 500.0)));
    }

    /// The window has a size of its own outside: it gives back nothing there
    /// of what it took inside, which it still owes inside. And the reverse.
    #[test]
    fn the_width_taken_in_one_place_is_not_owed_in_the_other() {
        let ctx = egui::Context::default();
        let window = egui::Id::unique("w");
        let room = Room {
            own: 655.0,
            wide: 803.0,
            left: 60.0,
            shift: 0.0,
        };
        ctx.data_mut(|d| d.insert_persisted(key(window, false), room));
        sized_outside(&ctx, 1200.0);
        opens_outside(&ctx, window);
        go(&ctx, true);
        assert!(!give_back(&ctx, "w"), "nothing was taken outside");
        assert!(crate::outside::take_resizes(&ctx).is_empty(), "its width outside stays");
        take(&ctx, "w", 100.0);
        assert_eq!(crate::outside::take_resizes(&ctx), [(window, egui::vec2(1300.0, 500.0), false)]);
        sized_outside(&ctx, 1300.0);
        go(&ctx, false);
        let inside = ctx.data_mut(|d| d.get_persisted::<Room>(key(window, false)));
        assert_eq!(inside, Some(room), "still owed inside, as it was");
        go(&ctx, true);
        assert!(give_back(&ctx, "w"), "owed outside");
        assert_eq!(crate::outside::take_resizes(&ctx), [(window, egui::vec2(1200.0, 500.0), false)]);
        assert!(!taken(&ctx, "w"));
    }

    /// First sent outside with its panel open, a window opens at the size it
    /// has inside: what the panel took is owed there too.
    #[test]
    fn a_window_first_sent_outside_owes_what_it_took_inside() {
        let ctx = egui::Context::default();
        let window = egui::Id::unique("w");
        let room = Room {
            own: 655.0,
            wide: 803.0,
            left: 60.0,
            shift: 0.0,
        };
        ctx.data_mut(|d| d.insert_persisted(key(window, false), room));
        opens_outside(&ctx, window);
        go(&ctx, true);
        sized_outside(&ctx, 803.0);
        assert!(give_back(&ctx, "w"));
        assert_eq!(crate::outside::take_resizes(&ctx), [(window, egui::vec2(655.0, 500.0), false)]);
    }

    /// Maximized outside, a window takes no size: its debt waits for its
    /// restored one, and its panel takes nothing.
    #[test]
    fn a_maximized_window_gives_its_width_back_once_restored() {
        let ctx = egui::Context::default();
        let window = egui::Id::unique("w");
        go(&ctx, true);
        sized_outside(&ctx, 716.0);
        take(&ctx, "w", 103.0);
        let _ = crate::outside::take_resizes(&ctx);
        let maximized = |on: bool| {
            ctx.input_mut_for(egui::ViewportId(window), |i| {
                i.raw.viewports.entry(i.raw.viewport_id).or_default().maximized = Some(on);
            });
        };
        maximized(true);
        sized_outside(&ctx, 1920.0);
        assert!(!give_back(&ctx, "w"));
        assert!(taken(&ctx, "w") && crate::outside::take_resizes(&ctx).is_empty());
        maximized(false);
        sized_outside(&ctx, 819.0);
        assert!(give_back(&ctx, "w"));
        assert_eq!(crate::outside::take_resizes(&ctx), [(window, egui::vec2(716.0, 500.0), false)]);
    }

    #[test]
    fn a_window_owes_what_its_panel_added() {
        let room = Room {
            own: 655.0,
            wide: 803.0,
            left: 0.0,
            shift: 0.0,
        };
        assert_eq!(room.own_width(803.4), Some(655.0), "the very width it had");
        assert_eq!(room.own_width(903.0), Some(755.0), "widened since by 100");
        assert_eq!(room.own_width(783.0), Some(635.0), "a little narrower");
        assert_eq!(room.own_width(700.0), None, "another width, the user's");
    }
}
