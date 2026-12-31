//! The HUDs chosen as a photo's only subject fill its frame
//! (`snapshot::isolate::huds_fill_frame`, AV-5673; an Aurora addition).
//! They keep their arrangement and are drawn by the HUD pass as ever: only
//! the projection is closer, so that they are as sharp as the photo.
//!
//! What counts is what the photographer sees: a HUD often parks the panels
//! it is not showing beyond the edges of the screen (#626). Those neither
//! widen the framing nor come into view in the frame's empty sides, even
//! once the HUD has made itself invisible: the photo is then empty, as the
//! screen is.
use super::*;
use aurora_render::HudView;

/// A panel that overlaps the screen by no more than this share of its height
/// is beyond it (a pixel or two of a window).
const SLIVER: f32 = 0.0015;

/// How the HUDs shown fill the photo's frame.
pub(super) struct HudFill {
    pub view: HudView,
    /// Their prims beyond the screen: not drawn.
    pub parked: Vec<usize>,
}

/// A prim of the HUDs chosen.
#[derive(Debug, Clone, Copy)]
struct Prim {
    idx: usize,
    /// Its bounds, in pixels.
    rect: [f32; 4],
    /// It has a face to see.
    seen: bool,
}

/// Of `prims`, the bounds of those seen on `screen`, and those seen beyond
/// it. When none is on it at all (a HUD dragged away), those beyond count;
/// a HUD that is there but invisible has nothing to frame (no bounds).
fn on_screen(prims: &[Prim], screen: [f32; 4]) -> (Option<[f32; 4]>, Vec<usize>) {
    // (the sliver of a panel that shows at the edge is not a panel shown;
    // measured on the screen, not in pixels: the photo is larger than the
    // viewfinder's frame, and holds the same panels)
    let sliver = (screen[3] - screen[1]) * SLIVER;
    let on = |r: &[f32; 4]| r[2].min(screen[2]) - r[0].max(screen[0]) > sliver && r[3].min(screen[3]) - r[1].max(screen[1]) > sliver;
    let any = prims.iter().any(|p| on(&p.rect));
    let (shown, parked): (Vec<&Prim>, Vec<&Prim>) = prims.iter().filter(|p| p.seen).partition(|p| !any || on(&p.rect));
    let bounds = shown.iter().fold(hud::NO_BOUNDS, |all, p| hud::joined(all, p.rect));
    let bounds = bounds.iter().all(|v| v.is_finite()).then_some(bounds);
    (bounds, parked.into_iter().map(|p| p.idx).collect())
}

impl Scene {
    /// The view in which the HUDs kept on screen (`World::kept_huds`) fill
    /// the area they are laid out in; None while nothing of them shows.
    pub(super) fn hud_fill(&self, world: &World, size: [u32; 2]) -> Option<HudFill> {
        let view = world.hud_view(size, -1.0, 1.0);
        let prims: Vec<Prim> = world
            .kept_huds
            .iter()
            .flatten()
            .filter_map(|id| world.objects.index_of_uuid(id))
            .flat_map(|root| crate::build::family(world, root))
            .filter(|&idx| self.gpu.get(idx).is_some_and(|g| g.hud && g.geom.is_some()))
            .filter_map(|idx| {
                Some(Prim {
                    idx,
                    rect: self.hud_prim_rect(world, idx, view)?,
                    seen: self.hud_prim_seen(idx),
                })
            })
            .collect();
        let (bounds, parked) = on_screen(&prims, view.screen_bounds());
        let view = world.hud_fill_view.or_else(|| Some(view.filling(bounds?)))?;
        Some(HudFill { view, parked })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: [f32; 4] = [0.0, 0.0, 1000.0, 800.0];

    fn prim(idx: usize, rect: [f32; 4]) -> Prim {
        Prim { idx, rect, seen: true }
    }

    #[test]
    fn panels_parked_beyond_the_screen_do_not_count() {
        let (shown, half, touching, away) = (
            prim(1, [100.0, 100.0, 300.0, 200.0]),
            prim(2, [900.0, 700.0, 1100.0, 900.0]),
            prim(3, [999.5, 0.0, 1500.0, 800.0]),
            prim(4, [-900.0, 100.0, -100.0, 200.0]),
        );
        let (bounds, parked) = on_screen(&[shown, half, touching, away], SCREEN);
        assert_eq!(bounds, Some([100.0, 100.0, 1100.0, 900.0]));
        assert_eq!(parked, [3, 4]);
        // the photo, five times the viewfinder's frame, holds the same panels
        let large = |r: [f32; 4]| r.map(|v| v * 5.0);
        let prims = [shown, half, touching, away].map(|p| prim(p.idx, large(p.rect)));
        assert_eq!(on_screen(&prims, large(SCREEN)), (bounds.map(large), parked));
        // a HUD dragged off the screen is framed all the same
        assert_eq!(on_screen(&[away], SCREEN), (Some(away.rect), Vec::new()));
        assert_eq!(on_screen(&[], SCREEN), (None, Vec::new()));
    }

    /// The panels a HUD parks do not come into view once what it had on the
    /// screen is invisible.
    #[test]
    fn a_hud_that_made_itself_invisible_frames_nothing() {
        let away = prim(4, [-900.0, 100.0, -100.0, 200.0]);
        let mut root = prim(1, [100.0, 100.0, 300.0, 200.0]);
        root.seen = false;
        assert_eq!(on_screen(&[root, away], SCREEN), (None, vec![4]));
        // an invisible root does not widen what is framed
        let button = prim(2, [120.0, 120.0, 160.0, 140.0]);
        assert_eq!(on_screen(&[root, button, away], SCREEN), (Some(button.rect), vec![4]));
        // nor does it count once the whole HUD is beyond the screen
        root.rect = [-900.0, 0.0, -100.0, 700.0];
        assert_eq!(on_screen(&[root, away], SCREEN), (Some(away.rect), Vec::new()));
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

        // the parts of a photo keep the view of the first, whatever the HUD
        // becomes meanwhile; the next photo frames it anew
        world.objects.get_mut(front).unwrap().scale = small * 2.0;
        world.hud_fill_view = Some(view);
        scene.build_huds(&world, [1000, 720], true, |_| None);
        let held = scene.lists.hud_view.unwrap();
        assert_eq!((held.area, held.zoom), (view.area, view.zoom));
        assert_eq!(scene.hud_own, [front], "its parked panel stays out");
        world.hud_fill_view = None;
        scene.build_huds(&world, [1000, 720], true, |_| None);
        assert_ne!(scene.lists.hud_view.unwrap().area, view.area);
    }
}
