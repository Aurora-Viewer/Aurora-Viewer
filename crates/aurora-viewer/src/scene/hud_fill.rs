//! The HUDs chosen as a photo's only subject fill its frame
//! (`snapshot::isolate::huds_fill_frame`, AV-5673; an Aurora addition).
//! They keep their arrangement and are drawn by the HUD pass as ever: only
//! the projection is closer, so that they are as sharp as the photo.
//!
//! What counts is what the photographer sees: a HUD often parks the panels
//! it is not showing beyond the edges of the screen (#626). Those neither
//! widen the framing nor come into view in the frame's empty sides.
use super::*;
use aurora_render::HudView;

/// How the HUDs shown fill the photo's frame.
pub(super) struct HudFill {
    pub view: HudView,
    /// Their prims beyond the screen: not drawn.
    pub parked: Vec<usize>,
}

/// Of `prims` (bounds in pixels), the bounds of those on `screen`, and those
/// beyond it; when none is on it (a HUD dragged away), all of them count.
fn on_screen(prims: &[(usize, [f32; 4])], screen: [f32; 4]) -> Option<([f32; 4], Vec<usize>)> {
    // (a pixel of a panel that shows at the edge is not a panel shown)
    let seen = |r: &[f32; 4]| r[2].min(screen[2]) - r[0].max(screen[0]) > 1.0 && r[3].min(screen[3]) - r[1].max(screen[1]) > 1.0;
    let any = prims.iter().any(|(_, r)| seen(r));
    let (shown, parked): (Vec<_>, Vec<_>) = prims.iter().copied().partition(|(_, r)| !any || seen(r));
    let bounds = shown.iter().fold(hud::NO_BOUNDS, |all, (_, r)| hud::joined(all, *r));
    bounds
        .iter()
        .all(|v| v.is_finite())
        .then(|| (bounds, parked.into_iter().map(|(idx, _)| idx).collect()))
}

impl Scene {
    /// The view in which the HUDs kept on screen (`World::kept_huds`) fill
    /// the area they are laid out in; None while nothing of them shows.
    pub(super) fn hud_fill(&self, world: &World, size: [u32; 2]) -> Option<HudFill> {
        let view = world.hud_view(size, -1.0, 1.0);
        let prims: Vec<(usize, [f32; 4])> = world
            .kept_huds
            .iter()
            .flatten()
            .filter_map(|id| world.objects.index_of_uuid(id))
            .flat_map(|root| crate::build::family(world, root))
            .filter(|&idx| self.hud_prim_seen(idx))
            .filter_map(|idx| Some((idx, self.hud_prim_rect(world, idx, view)?)))
            .collect();
        let (bounds, parked) = on_screen(&prims, view.screen_bounds())?;
        Some(HudFill {
            view: view.filling(bounds),
            parked,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panels_parked_beyond_the_screen_do_not_count() {
        let screen = [0.0, 0.0, 1000.0, 800.0];
        let (shown, half, touching, away) = (
            (1, [100.0, 100.0, 300.0, 200.0]),
            (2, [900.0, 700.0, 1100.0, 900.0]),
            (3, [999.5, 0.0, 1500.0, 800.0]),
            (4, [-900.0, 100.0, -100.0, 200.0]),
        );
        let (bounds, parked) = on_screen(&[shown, half, touching, away], screen).unwrap();
        assert_eq!(bounds, [100.0, 100.0, 1100.0, 900.0]);
        assert_eq!(parked, [3, 4]);
        // a HUD dragged off the screen is framed all the same
        assert_eq!(on_screen(&[away], screen), Some((away.1, Vec::new())));
        assert_eq!(on_screen(&[], screen), None);
    }

    /// The HUD chosen fills the frame, its parked panel is neither drawn nor
    /// picked, and the picks follow what is drawn.
    #[test]
    fn a_hud_alone_fills_the_photo_frame() {
        let (mut world, mut scene, front, back) = hud::tests::two_huds();
        // one HUD: the prim behind is a panel parked beyond the right edge
        let id = world.objects.get(front).unwrap().full_id;
        let (key, panel_id) = world.objects.get(back).map(|o| (o.key, o.full_id)).unwrap();
        let mut panel = crate::demo::hud::object(31, false);
        panel.local_id = key.local_id;
        panel.full_id = panel_id;
        panel.parent_id = world.objects.get(front).unwrap().key.local_id;
        panel.state = 0;
        panel.position = Vec3::new(1.0, -4.0, 0.0);
        assert_eq!(world.objects.upsert(key.region, panel), back);
        let small = Vec3::new(0.01, 0.2, 0.1);
        for idx in [front, back] {
            world.objects.get_mut(idx).unwrap().scale = small;
        }
        world.hud_area = Some([140.0, 0.0, 860.0, 720.0]);
        world.kept_huds = Some(vec![id]);
        scene.build_huds(&world, [1000, 720], true, |_| None);
        assert_eq!(scene.hud_own.len(), 2, "in place, every prim is listed");
        let before = scene.hud_rect(&world, front, scene.lists.hud_view.unwrap()).unwrap();

        world.hud_fill = true;
        scene.build_huds(&world, [1000, 720], true, |_| None);
        assert_eq!(scene.hud_own, [front]);
        let view = scene.lists.hud_view.unwrap();
        let r = scene.hud_prim_rect(&world, front, view).unwrap();
        assert!(
            r[2] - r[0] > (before[2] - before[0]).min(200.0) * 2.0,
            "enlarged: {before:?} to {r:?}"
        );
        assert!(((r[0] + r[2]) * 0.5 - 500.0).abs() < 0.5 && ((r[1] + r[3]) * 0.5 - 360.0).abs() < 0.5);
        assert!(
            ((r[2] - r[0]) - 720.0 * aurora_render::hud::FILL).abs() < 1.0,
            "the width of the frame"
        );
        assert_eq!(scene.hud_seen_pick(&world, (r[0] + 4.0, 360.0)), Some(front));
        assert_eq!(scene.hud_seen_pick(&world, (r[0] - 4.0, 360.0)), None);
    }
}
