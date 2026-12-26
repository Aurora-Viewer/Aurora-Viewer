//! The room a window takes for a panel opened in it (the members beside a
//! group chat, #7354): the window widens by what the panel lacks, from the
//! size the user gave it, and gives that width back when the panel closes.
//! What it took is kept with the layout, so a window left wide is brought
//! back at the next launch, where the panel starts closed, and a group of
//! windows remembers the user's width (`cascade::shown`).

use super::{floater_expanded_size, floater_minimized, floater_outside, place_floater, size_floater};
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

fn key(window: Id) -> Id {
    window.with("panel_room")
}

/// Widen the floater `id` by `extra` from the size it has, moved left only
/// by what would leave the work area. In a work area too narrow for all of
/// it, the window takes what there is.
pub(crate) fn take(ctx: &egui::Context, id: &str, extra: f32) {
    let window = Id::unique(id);
    ctx.data_mut(|d| forget(d, window));
    let Some(size) = floater_expanded_size(ctx, id) else {
        return;
    };
    let room = if floater_outside(ctx, window) {
        // (the system places it; `outside::resize` fits it to the screen)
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
        ctx.data_mut(|d| d.insert_persisted(key(window), room));
    }
}

/// The floater `id` still has width it took for its panel.
pub(crate) fn taken(ctx: &egui::Context, id: &str) -> bool {
    ctx.data_mut(|d| d.get_persisted::<Room>(key(Id::unique(id)))).is_some()
}

/// The panel closed: the floater `id` gives back what it took; false when
/// its size stays. A window not measured yet, minimized (sizing it would
/// expand it) or just expanded (still measured as its title bar), gives it
/// back later: call it as long as the panel is closed.
pub(crate) fn give_back(ctx: &egui::Context, id: &str) -> bool {
    let window = Id::unique(id);
    let Some(room) = ctx.data_mut(|d| d.get_persisted::<Room>(key(window))) else {
        return false;
    };
    let outside = floater_outside(ctx, window);
    let rect = ctx.memory(|m| m.area_rect(window));
    let resizing = ctx.data(|d| d.get_temp::<bool>(window.with("restore_size"))).unwrap_or(false);
    if !outside && (rect.is_none() || resizing || floater_minimized(ctx, id)) {
        return false;
    }
    let Some(size) = floater_expanded_size(ctx, id) else {
        return false;
    };
    ctx.data_mut(|d| forget(d, window));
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

/// The window owes nothing: it is new, or back to its default size.
pub(super) fn forget(data: &mut egui::util::IdTypeMap, window: Id) {
    data.remove::<Room>(key(window));
}

/// The rect of the window as the user left it, without what its panel took:
/// the one its group remembers.
pub(super) fn own_rect(data: &mut egui::util::IdTypeMap, window: Id, rect: Rect) -> Rect {
    let Some((room, own)) = data
        .get_persisted::<Room>(key(window))
        .and_then(|room| Some((room, room.own_width(rect.width())?)))
    else {
        return rect;
    };
    let shift = room.shift.min(rect.width() - own);
    Rect::from_min_size(rect.min + Vec2::new(shift, 0.0), Vec2::new(own, rect.height()))
}

#[cfg(test)]
mod tests {
    use super::Room;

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
