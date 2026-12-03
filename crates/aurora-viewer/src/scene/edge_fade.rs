//! Objects fading at the draw distance (Preferences › Graphics, Aurora's own,
//! off by default): an object that comes within it, or goes past it, does so
//! over a moment. Firestorm draws it whole or not at all.
//!
//! The GPU's culling keeps how much of each face is gone
//! (`aurora_render::gpu_cull::edge_fade`) and the shaders leave it out
//! (object.wgsl `edge_out`). Avatars, what they wear and rigged meshes are
//! left whole, and so is everything with the CPU lists (`AURORA_CPU_CULL=1`).
//! An object that arrives within the draw distance is the rez effect's
//! (rez.rs), not this one's.

use std::time::Instant;

/// Whether the objects fade: `AURORA_OBJECT_FADE` (1 or 0) over the setting.
pub fn on(setting: bool) -> bool {
    static FORCED: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    let forced = *FORCED.get_or_init(|| forced(std::env::var("AURORA_OBJECT_FADE").ok().as_deref()));
    forced.unwrap_or(setting)
}

fn forced(value: Option<&str>) -> Option<bool> {
    match value.map(str::trim) {
        Some("1") => Some(true),
        Some("0") => Some(false),
        _ => None,
    }
}

#[derive(Default)]
pub struct EdgeFade {
    pub on: bool,
    last: Option<Instant>,
}

impl EdgeFade {
    /// This frame's fade (`GpuCullView::edge`): zero while off.
    pub fn next(&mut self, draw_distance: f32, now: Instant) -> [f32; 2] {
        if !self.on {
            self.last = None;
            return [0.0; 2];
        }
        let dt = self.last.map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f32());
        self.last = Some(now);
        aurora_render::gpu_cull::edge(draw_distance, dt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_variable_wins_over_the_setting() {
        assert_eq!(forced(None), None);
        assert_eq!(forced(Some(" 1 ")), Some(true));
        assert_eq!(forced(Some("0")), Some(false));
        assert_eq!(forced(Some("maybe")), None);
    }

    #[test]
    fn the_fade_follows_the_frames_and_stops_when_off() {
        let start = Instant::now();
        let mut fade = EdgeFade::default();
        assert_eq!(fade.next(128.0, start), [0.0; 2]);
        fade.on = true;
        assert!(fade.next(128.0, start)[0] > 0.0);
        let slow = fade.next(128.0, start + Duration::from_millis(100))[1];
        let fast = fade.next(128.0, start + Duration::from_millis(110))[1];
        assert!(slow > fast * 8.0, "{slow} {fast}");
        fade.on = false;
        assert_eq!(fade.next(128.0, start + Duration::from_millis(120)), [0.0; 2]);
    }
}
