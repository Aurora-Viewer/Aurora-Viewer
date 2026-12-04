//! Responsive account sizes and the wide, two-column host-inspired stage.
use egui::{Rect, pos2};

#[derive(Clone, Copy)]
pub struct HostStage {
    pub hero: Rect,
    pub accounts: Rect,
    pub controls: Rect,
}

/// Height the footer's community links take above the bottom of the screen
/// (`chrome::footer`: 20 points of margin, a 30-point row of buttons and the
/// "Join the community" line), plus a gap.
const FOOTER_CLEARANCE: f32 = 84.0;

/// The wide stage's bottom line: 80 units above the bottom of its 1080-line
/// drawing, and never lower than the footer's community links, which keep
/// their size on a shorter window.
pub fn host_bottom_line(screen: Rect) -> f32 {
    let u = (screen.height() / 1080.0).max(0.4);
    screen.bottom() - (80.0 * u).max(FOOTER_CLEARANCE)
}

pub struct Layout {
    pub host: Option<HostStage>,
    pub sidebar: Option<f32>,
    pub main_width: f32,
    pub per_page: usize,
    pub paginated: bool,
    pub card_width: f32,
    pub margin: i8,
    pub gap: f32,
    pub arrow_space: f32,
    pub peek: f32,
    pub scale: f32,
    pub text_scale: f32,
}

impl Layout {
    pub fn new(screen: Rect, count: usize) -> Self {
        // A short or narrow window keeps the established scrollable cards.
        // Vulpex: the wide stage follows the KRS viewer's login screen
        // (src/vulpex/login_stage.rs), laid out on a 1080-line drawing.
        let host = (screen.width() >= 1500.0 && screen.height() >= 800.0).then(|| {
            let u = (screen.height() / 1080.0).max(0.4);
            let margin = 40.0 * u;
            let column = screen.left() + screen.width() * 0.715;
            let bottom_line = host_bottom_line(screen);
            let accounts = Rect::from_min_max(
                pos2(screen.left() + margin + 16.0 * u, bottom_line - 132.0 * u),
                pos2(column - 30.0 * u, bottom_line - 30.0 * u),
            );
            HostStage {
                hero: Rect::from_min_max(
                    pos2(screen.left() + margin, screen.top() + 94.0 * u),
                    pos2(column - 54.0 * u, accounts.top() - 12.0 * u),
                ),
                accounts,
                controls: Rect::from_min_max(
                    pos2(column, screen.top() + 120.0 * u),
                    pos2(screen.right() - margin, bottom_line - 30.0 * u),
                ),
            }
        });
        let sidebar = (screen.width() >= 1440.0).then(|| (320.0 + (screen.width() - 1440.0) * 0.035).min(370.0));
        let main_width = sidebar.map_or(screen.width() - 48.0, |width| screen.width() - 2.0 * (32.0 + width + 24.0));
        let growth = (screen.width() / 1600.0).min(screen.height() / 900.0).max(1.0);
        let scale = (1.0 + (growth - 1.0) * 0.4).min(1.22);
        let gap = (16.0 * scale).min(24.0);
        let arrow_space = 52.0 + 2.0 * gap;
        // Up to three profiles form a fixed row. A carousel has an odd
        // number of full cards so its selected card can be exactly centred.
        let paginated = count > 3;
        let per_page = if paginated {
            if main_width - arrow_space >= 3.0 * 216.0 + 2.0 * gap + 80.0 {
                3
            } else {
                1
            }
        } else {
            count.max(1)
        };
        let shown = count.min(per_page).max(1);
        let peek = if paginated {
            ((main_width - arrow_space - 216.0 * shown as f32 - gap * shown.saturating_sub(1) as f32) / 2.0).clamp(0.0, 88.0 * scale)
        } else {
            0.0
        };
        let card_width = (264.0 * scale)
            .min(
                (main_width - if paginated { arrow_space + 2.0 * peek } else { 0.0 } - gap * shown.saturating_sub(1) as f32) / shown as f32,
            )
            .max(1.0);
        Self {
            host,
            sidebar,
            main_width,
            per_page,
            paginated,
            card_width,
            margin: ((if screen.height() < 800.0 { 12.0 } else { 16.0 }) * scale).round() as i8,
            gap,
            arrow_space,
            peek,
            scale,
            text_scale: 1.0 + (scale - 1.0) * 0.4,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn host_stage_keeps_portrait_strip_and_controls_in_separate_columns() {
        let screen = |w, h| Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, h));
        for (w, h) in [(1500.0, 800.0), (1600.0, 900.0), (2560.0, 1440.0)] {
            let layout = Layout::new(screen(w, h), 8);
            let stage = layout.host.expect("wide login stage");
            assert!(stage.hero.right() + 24.0 <= stage.controls.left());
            assert!(stage.accounts.top() >= stage.hero.bottom());
            assert!(stage.accounts.bottom() < h - 55.0);
            assert!(stage.controls.bottom() <= stage.accounts.bottom());
        }
        assert!(Layout::new(screen(1280.0, 720.0), 8).host.is_none());
        assert!(Layout::new(screen(1600.0, 620.0), 8).host.is_none());
    }

    #[test]
    fn cards_grow_and_pages_fit_without_touching_the_sidebar() {
        let screen = |w, h| Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, h));
        let normal = Layout::new(screen(1600.0, 900.0), 2);
        let large = Layout::new(screen(2560.0, 1440.0), 2);
        assert!(large.card_width > normal.card_width * 1.15 && large.card_width <= normal.card_width * 1.25);
        for size in [
            (800.0, 560.0),
            (1280.0, 720.0),
            (1440.0, 900.0),
            (1600.0, 900.0),
            (2560.0, 1440.0),
            (3440.0, 1440.0),
        ] {
            for count in [1, 2, 3, 4, 8] {
                let layout = Layout::new(screen(size.0, size.1), count);
                let shown = count.min(layout.per_page);
                let row = shown as f32 * layout.card_width
                    + shown.saturating_sub(1) as f32 * layout.gap
                    + if layout.paginated { layout.arrow_space } else { 0.0 };
                let row = row + 2.0 * layout.peek;
                assert!(
                    row <= layout.main_width + 0.1,
                    "{size:?}, {count} profiles: {row} > {}",
                    layout.main_width
                );
                assert_eq!(layout.paginated, count > layout.per_page);
                assert!(layout.per_page <= 3);
                assert_eq!(layout.peek > 0.0, layout.paginated);
                if let Some(width) = layout.sidebar {
                    assert!(size.0 / 2.0 + row / 2.0 + 24.0 <= size.0 - 32.0 - width + 0.1);
                }
            }
        }
    }
}
