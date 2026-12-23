//! Region: the health of the simulator of the agent's region (SimStats),
//! its time dilation over the minute and where the time of its frames
//! goes.

use super::draw::{self, Line, Segment};
use super::snapshot::{HISTORY, RegionHealth, Snapshot};
use super::{Action, Monitor, fmt};
use crate::theme::Palette;
use aurora_i18n::tr;
use egui::vec2;

/// Smooth, slowed or struggling, as the Region window says it
/// (`ui/region/overview.rs`): by the time dilation and the spare time.
/// None when the report has neither, so no badge rests on missing data.
fn state(p: &Palette, r: &RegionHealth) -> Option<(egui::Color32, &'static str)> {
    if r.dilation.is_none() && r.spare_ms.is_none() {
        return None;
    }
    let dilation = r.dilation.unwrap_or(1.0);
    let spare = r.spare_ms.unwrap_or(1.0);
    Some(if dilation < 0.75 {
        (p.danger, tr!("monitor-sim-struggling"))
    } else if dilation < 0.95 || spare <= 0.5 {
        (p.warn, tr!("monitor-sim-slowed"))
    } else {
        (p.success, tr!("monitor-sim-smooth"))
    })
}

pub(super) fn show(ui: &mut egui::Ui, p: &Palette, m: &mut Monitor, s: &Snapshot, out: &mut Vec<Action>) {
    let Some(r) = &s.region else {
        super::heading(ui, p, tr!("monitor-tab-region"), tr!("monitor-region-sub"), |_| {});
        draw::text(ui, tr!("monitor-no-region-stats"), draw::BODY, p.muted);
        return;
    };
    let badge = state(p, r);
    let sub = if r.name.is_empty() {
        tr!("monitor-region-sub").to_owned()
    } else {
        tr!("monitor-region-sub-named", name = r.name.clone())
    };
    super::heading(ui, p, tr!("monitor-tab-region"), &sub, |ui| {
        if let Some((dot, label)) = badge {
            draw::pill(ui, p, dot, label);
        }
    });
    let num = |v: Option<f32>, d: usize| v.map_or("–".into(), |v| aurora_i18n::number(f64::from(v), d));
    let count = |v: Option<f32>| v.map_or("–".into(), |v| fmt::count(v.max(0.0) as usize));
    let ms = |v: Option<f32>| v.map_or("–".into(), |v| fmt::ms(f64::from(v)));
    let tiles = [
        (tr!("region-time-dilation"), num(r.dilation, 2), tr!("monitor-real-time").to_owned()),
        (
            tr!("monitor-sim-fps"),
            num(r.fps, 1),
            tr!("monitor-physics", value = num(r.physics_fps, 1)),
        ),
        (
            tr!("monitor-script-time"),
            ms(r.script_ms),
            tr!("monitor-active-scripts", count = count(r.scripts)),
        ),
        (
            tr!("monitor-spare-time"),
            ms(r.spare_ms),
            tr!("monitor-of-frame", frame = ms(r.frame_ms)),
        ),
        (
            tr!("monitor-avatars"),
            count(r.agents),
            tr!("monitor-child-agents", count = count(r.child_agents)),
        ),
        (
            tr!("common-objects"),
            count(r.objects),
            if r.capacity > 0 {
                tr!(
                    "monitor-capacity",
                    capacity = fmt::count(r.capacity as usize),
                    free = count(r.objects.map(|objects| r.capacity as f32 - objects))
                )
            } else {
                String::new()
            },
        ),
    ];
    crate::ui::scroll_area::ScrollArea::vertical()
        .id_salt("monitor-region")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let gap = 10.0;
            let w = (ui.available_width() - gap * 2.0) / 3.0;
            for row in tiles.chunks(3) {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for (label, value, note) in row {
                        ui.allocate_ui_with_layout(vec2(w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                            ui.set_width(w);
                            draw::card(ui, p, |ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                draw::text(ui, *label, draw::BODY, p.muted);
                                draw::text(ui, value, 22.0, p.ink);
                                ui.add(egui::Label::new(egui::RichText::new(note).size(draw::SMALL).color(p.muted)).truncate());
                            });
                        });
                    }
                });
            }
            let dil = m.history.series(|pt| pt.dilation.map(f64::from));
            draw::card(ui, p, |ui| {
                draw::card_title(ui, p, tr!("region-time-dilation"), tr!("monitor-dilation-scale"));
                draw::graph(
                    ui,
                    p,
                    vec2(ui.available_width(), 70.0),
                    &[Line {
                        values: &dil,
                        color: p.teal,
                        fill: true,
                    }],
                    1.0,
                    HISTORY,
                    Some(&|i: usize| dil.get(i).map_or(String::new(), |v| aurora_i18n::number(*v, 2))),
                );
            });
            frame_card(ui, p, r, out);
        });
}

fn network_and_agents_ms(r: &RegionHealth) -> Option<f64> {
    [r.net_ms, r.agent_ms, r.images_ms, r.other_ms]
        .into_iter()
        .try_fold(0.0, |sum, time| time.map(|ms| sum + f64::from(ms.max(0.0))))
}

fn frame_card(ui: &mut egui::Ui, p: &Palette, r: &RegionHealth, out: &mut Vec<Action>) {
    let colors = draw::part_colors(p);
    let net = network_and_agents_ms(r);
    let parts = [
        (colors[0], tr!("monitor-sim-physics"), r.physics_ms.map(f64::from)),
        (colors[1], tr!("monitor-sim-scripts"), r.script_ms.map(f64::from)),
        (colors[2], tr!("monitor-sim-net-agents"), net),
        (p.raised, tr!("monitor-spare-time"), r.spare_ms.map(f64::from)),
    ];
    draw::card(ui, p, |ui| {
        draw::card_title(
            ui,
            p,
            tr!("monitor-sim-frame"),
            &r.frame_ms.map_or(String::new(), |v| fmt::ms(f64::from(v))),
        );
        let segments: Vec<Segment> = parts
            .iter()
            .map(|x| Segment {
                value: x.2.unwrap_or(0.0),
                color: x.0,
            })
            .collect();
        draw::segments(ui, p, 12.0, &segments, r.frame_ms.map_or(0.0, f64::from));
        ui.add_space(4.0);
        draw::legend(
            ui,
            p,
            4,
            &parts
                .iter()
                .map(|x| (x.0, x.1.to_owned(), x.2.map_or("–".into(), fmt::ms)))
                .collect::<Vec<_>>(),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            if draw::link(ui, p, tr!("monitor-top-scripts")).clicked() {
                out.push(Action::TopScripts);
            }
            if draw::link(ui, p, tr!("monitor-region-window")).clicked() {
                out.push(Action::RegionWindow);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_and_agents_requires_all_four_timings() {
        let report = |[net_ms, agent_ms, images_ms, other_ms]: [Option<f32>; 4]| RegionHealth {
            net_ms,
            agent_ms,
            images_ms,
            other_ms,
            ..RegionHealth::default()
        };
        assert_eq!(network_and_agents_ms(&report([None; 4])), None);
        for missing in 0..4 {
            let mut fields = [Some(1.0); 4];
            fields[missing] = None;
            assert_eq!(network_and_agents_ms(&report(fields)), None);
        }
        let zero = network_and_agents_ms(&report([Some(0.0); 4])).unwrap();
        assert_eq!(zero.to_bits(), 0.0f64.to_bits());
        assert_eq!(
            network_and_agents_ms(&report([Some(1.0), Some(2.0), Some(3.0), Some(4.0)])),
            Some(10.0)
        );
    }

    #[test]
    fn the_badge_needs_dilation_or_spare_time() {
        let p = crate::theme::Theme::default().palette();
        let label = |dilation, spare_ms| {
            state(
                &p,
                &RegionHealth {
                    dilation,
                    spare_ms,
                    ..RegionHealth::default()
                },
            )
            .map(|(_, label)| label)
        };
        assert_eq!(label(None, None), None);
        assert_eq!(label(Some(1.0), None), Some(tr!("monitor-sim-smooth")));
        assert_eq!(label(None, Some(0.2)), Some(tr!("monitor-sim-slowed")));
        assert_eq!(label(Some(0.5), Some(10.0)), Some(tr!("monitor-sim-struggling")));
    }
}
