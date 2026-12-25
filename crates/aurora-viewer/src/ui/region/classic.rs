// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/llfloaterregioninfo.cpp, newview/llfloaterregioninfo.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/skins/default/xui/en/panel_region_general.xml,
//   newview/skins/default/xui/en/panel_region_estate.xml,
//   newview/skins/default/xui/en/floater_region_info.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The classic "Region / Estate" window, chosen in Preferences › Aurora: the
//! Legacy Viewer's eight tabs in their order (floater_region_info.xml:
//! Region, Debug, Terrain, Estate, Covenant, Experiences, Access,
//! Environment; LLFloaterRegionInfo in newview/llfloaterregioninfo.cpp,
//! originally LGPL 2.1), plus "Region settings" after Region where the
//! region offers DispatchOpenRegionSettings, each showing the settings of its panel with the
//! controls, rules and messages Aurora's window uses: one data model, one
//! set of requests, two layouts.

use super::{RegionUi, View, estate_wide, interventions, manage, opensim, overview, people};
use crate::theme::Palette;
use crate::ui::widgets;
use crate::world::World;
use egui::Vec2;
use std::collections::HashMap;
use uuid::Uuid;

/// Id of the classic window (its own place and size).
pub const WINDOW: &str = "region_estate_classic";
pub(super) const SIZE: Vec2 = Vec2::new(820.0, 660.0);
pub(super) const MIN_SIZE: Vec2 = Vec2::new(640.0, 470.0);

/// The Legacy Viewer's tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Tab {
    #[default]
    Region,
    /// Aurora-Sim based grids only (LLPanelRegionOpenSettingsInfo).
    OpenSettings,
    Debug,
    Terrain,
    Estate,
    Covenant,
    Experiences,
    Access,
    Environment,
}

impl Tab {
    pub(super) const ALL: [Tab; 9] = [
        Tab::Region,
        Tab::OpenSettings,
        Tab::Debug,
        Tab::Terrain,
        Tab::Estate,
        Tab::Covenant,
        Tab::Experiences,
        Tab::Access,
        Tab::Environment,
    ];

    fn label(self) -> &'static str {
        match self {
            Tab::Region => aurora_i18n::tr!("region-classic-region"),
            Tab::OpenSettings => opensim::label(),
            Tab::Debug => aurora_i18n::tr!("region-classic-debug"),
            Tab::Terrain => aurora_i18n::tr!("region-classic-terrain"),
            Tab::Estate => aurora_i18n::tr!("region-classic-estate"),
            Tab::Covenant => aurora_i18n::tr!("region-manage-covenant"),
            Tab::Experiences => aurora_i18n::tr!("ui-land-manage-experiences"),
            Tab::Access => aurora_i18n::tr!("region-classic-access"),
            Tab::Environment => aurora_i18n::tr!("common-environment"),
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Tab::Region => "shield-filled",
            Tab::OpenSettings => opensim::ICON,
            Tab::Debug => "code",
            Tab::Terrain => "mountain-filled",
            Tab::Estate => "door-enter",
            Tab::Covenant => "gavel",
            Tab::Experiences => "flask-filled",
            Tab::Access => "users",
            Tab::Environment => "sun-high-filled",
        }
    }

    /// The tab of a Manage section of the demo (`demo_region.rs`'s
    /// numbering) or of People.
    pub fn of_section(section: Option<u8>, people: bool) -> Tab {
        if people {
            return Tab::Access;
        }
        match section {
            Some(0) => Tab::Estate,
            Some(2) => Tab::Terrain,
            Some(3) | Some(4) => Tab::Debug,
            Some(5) => Tab::Environment,
            Some(6) => Tab::Experiences,
            Some(7) => Tab::Covenant,
            Some(8) => Tab::OpenSettings,
            _ => Tab::Region,
        }
    }
}

/// The window's body: the tabs on the left, the panel on the right under
/// the region's name.
#[allow(clippy::too_many_arguments)]
pub(super) fn body(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut RegionUi,
    v: &View,
    world: &mut World,
    pics: &overview::Pictures<'_>,
    avatars: &HashMap<Uuid, egui::TextureHandle>,
    images: &HashMap<Uuid, egui::TextureHandle>,
) {
    let height = ui.available_height();
    let open_settings = opensim::available(world, v);
    if s.classic_tab == Tab::OpenSettings && !open_settings {
        s.classic_tab = Tab::Region;
    }
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(Vec2::new(150.0, height), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(150.0);
            for tab in Tab::ALL.into_iter().filter(|t| *t != Tab::OpenSettings || open_settings) {
                if widgets::navigation(ui, p, tab.icon(), tab.label(), s.classic_tab == tab).clicked() {
                    s.classic_tab = tab;
                }
            }
        });
        widgets::divider(ui, p);
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            crate::ui::scroll_area::ScrollArea::vertical()
                .id_salt(("region_estate_classic", s.classic_tab))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width(ui.available_width() - 6.0);
                    // the panels' "Region:" line: the header keeps the name
                    overview::header(ui, p, s, v, world, pics, true, true);
                    ui.add_space(8.0);
                    manage::demo(s, v, world);
                    panel(ui, p, s, v, world, avatars, images);
                    ui.add_space(4.0);
                });
        });
    });
}

#[allow(clippy::too_many_arguments)]
fn panel(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut RegionUi,
    v: &View,
    world: &mut World,
    avatars: &HashMap<Uuid, egui::TextureHandle>,
    images: &HashMap<Uuid, egui::TextureHandle>,
) {
    match s.classic_tab {
        // LLPanelRegionGeneralInfo: the region's facts over its rules (on
        // the tab the three viewers have them, panel_region_general.xml, in
        // the order of the overview's card; its type is in the header), the
        // telehub; its teleports home and message are with the other
        // interventions on Debug
        Tab::Region => {
            facts(ui, |ui| overview::region_facts(ui, p, v, world, true));
            manage::rules(ui, p, s, v, world);
        }
        Tab::OpenSettings => opensim::section(ui, p, s, v, world),
        // LLPanelRegionDebugInfo: the switches, Top lists, return, restart
        Tab::Debug => {
            manage::scripts(ui, p, s, v, world);
            ui.add_space(12.0);
            interventions::section(ui, p, s, v, world);
        }
        Tab::Terrain => manage::terrain(ui, p, s, v, world, images),
        // LLPanelEstateInfo: the owner over the access (panel_region_estate.xml;
        // the header has the estate's name)
        Tab::Estate => {
            facts(ui, |ui| overview::owner_fact(ui, p, v, world));
            manage::access(ui, p, s, v, world);
        }
        Tab::Covenant => estate_wide::covenant(ui, p, s, v, world),
        Tab::Experiences => estate_wide::experiences(ui, p, s, v, world),
        Tab::Access => people::show(ui, p, s, v, world, avatars, images, true),
        Tab::Environment => estate_wide::environment(ui, p, s, v, world),
    }
}

/// Lines of facts at the top of a tab, as close as a card's.
fn facts(ui: &mut egui::Ui, lines: impl FnOnce(&mut egui::Ui)) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.spacing_mut().interact_size.y = 16.0;
        lines(ui);
    });
    ui.add_space(12.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::estate::Role;
    use crate::world::land::Covenant;
    use aurora_net::estate::{EstateEvent, EstateInfo, RegionDetails};
    use std::sync::Arc;

    const OWNER: Uuid = Uuid::from_u128(0x0E);
    const REGION_OWNER: Uuid = Uuid::from_u128(0x0F);
    const VERSION: &str = "Second Life Server 2026.10.02.4893";

    fn world() -> World {
        World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()))
    }

    fn view(owner: Uuid) -> View {
        View {
            handle: aurora_net::origin_to_handle(1012 * 256, 998 * 256),
            role: Role::Resident,
            shown: Role::Resident,
            name: "Region".into(),
            sim_access: 13,
            flags: 0,
            owner,
            product: String::new(),
            same_region: true,
        }
    }

    /// The texts of a frame of the classic window on `tab`.
    fn texts(tab: Tab, v: &View, world: &mut World) -> Vec<String> {
        fn collect(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => out.push(t.galley.text().to_owned()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, out)),
                _ => {}
            }
        }
        let (ctx, p) = (egui::Context::default(), crate::theme::Theme::default().palette());
        crate::theme::Theme::default().apply(&ctx, 0.0);
        let mut s = RegionUi {
            classic_tab: tab,
            ..Default::default()
        };
        let none = HashMap::new();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SIZE)),
            ..Default::default()
        };
        let output = crate::ui::login::test_output(ctx.run_ui(input, |ui| {
            let pics = overview::Pictures { avatars: &none, map: None };
            body(ui, &p, &mut s, v, world, &pics, &none, &none);
        }));
        let mut out = Vec::new();
        for clipped in &output.shapes {
            collect(&clipped.shape, &mut out);
        }
        out
    }

    fn after<'a>(texts: &'a [String], key: &str) -> Option<&'a str> {
        let at = texts.iter().position(|t| t == key)?;
        texts.get(at + 1).map(String::as_str)
    }

    #[test]
    fn the_region_tab_has_the_position_the_version_and_the_estate_id() {
        let (mut world, v) = (world(), view(REGION_OWNER));
        world.estate.open(v.handle);
        // nothing answered yet: the position alone is known
        let t = texts(Tab::Region, &v, &mut world);
        // the header has the type: no line repeats it
        assert_eq!(after(&t, aurora_i18n::tr!("region-type")), None);
        assert_eq!(after(&t, aurora_i18n::tr!("region-grid-position")), Some("(1012, 998)"));
        assert_eq!(after(&t, aurora_i18n::tr!("region-server")), Some("—"));
        assert_eq!(
            after(&t, aurora_i18n::tr!("region-estate-id")),
            Some(aurora_i18n::tr!("common-loading"))
        );
        // another region's version is not this one's
        world.estate.apply(EstateEvent::SimVersion {
            handle: aurora_net::origin_to_handle(1013 * 256, 998 * 256),
            version: "Elsewhere 1".into(),
        });
        let t = texts(Tab::Region, &v, &mut world);
        assert_eq!(after(&t, aurora_i18n::tr!("region-server")), Some("—"));
        world.estate.apply(EstateEvent::SimVersion {
            handle: v.handle,
            version: VERSION.into(),
        });
        world.estate.apply(EstateEvent::RegionInfo {
            handle: v.handle,
            info: Arc::new(RegionDetails {
                estate_id: 104_123,
                ..Default::default()
            }),
        });
        let t = texts(Tab::Region, &v, &mut world);
        assert_eq!(after(&t, aurora_i18n::tr!("region-server")), Some(VERSION));
        assert_eq!(after(&t, aurora_i18n::tr!("region-estate-id")), Some("104123"));
    }

    #[test]
    fn the_estate_tab_has_the_owner() {
        let mut world = world();
        let v = view(REGION_OWNER);
        world.estate.open(v.handle);
        world.social.names.insert(REGION_OWNER, "Region Holder".into());
        let name = aurora_net::AvatarNameData {
            id: OWNER,
            username: "estate.holder".into(),
            display_name: "Jane".into(),
            legacy_first: "Estate".into(),
            legacy_last: "Holder".into(),
            is_default: false,
            next_update: 0.0,
        };
        world.social.avatar_names.on_display_names(&[name], &[], None);
        let (key, loading) = (role_key(), aurora_i18n::tr!("common-loading"));
        // the estate has not answered: loading, never the region's owner
        let t = texts(Tab::Estate, &v, &mut world);
        assert_eq!(after(&t, key), Some(loading));
        // a resident has the covenant's answer, another region's does not count
        let covenant = |handle| Covenant {
            handle,
            id: Uuid::nil(),
            timestamp: 0,
            estate_name: String::new(),
            estate_owner: OWNER,
            text: None,
        };
        world.land.covenant = Some(covenant(v.handle + 1));
        assert_eq!(after(&texts(Tab::Estate, &v, &mut world), key), Some(loading));
        world.land.covenant = Some(covenant(v.handle));
        // with the username, as the agent links of the reference viewers
        let t = texts(Tab::Estate, &v, &mut world);
        assert_eq!(after(&t, key), Some("Jane (Estate Holder)"));
        // the other tabs stay as they were
        assert_eq!(after(&texts(Tab::Terrain, &v, &mut world), key), None);
        // who manages the estate has estateupdateinfo's
        world.land.covenant = None;
        world.estate.apply(EstateEvent::EstateInfo {
            handle: v.handle,
            info: Arc::new(EstateInfo {
                owner: OWNER,
                ..Default::default()
            }),
        });
        let t = texts(Tab::Estate, &v, &mut world);
        assert_eq!(after(&t, key), Some("Jane (Estate Holder)"));
    }

    fn role_key() -> &'static str {
        super::super::role_name(Role::Owner)
    }

    #[test]
    fn the_demo_sections_open_their_tab() {
        assert_eq!(Tab::of_section(Some(0), false), Tab::Estate);
        assert_eq!(Tab::of_section(Some(4), false), Tab::Debug);
        assert_eq!(Tab::of_section(None, true), Tab::Access);
        assert_eq!(Tab::of_section(None, false), Tab::Region);
        assert_eq!(Tab::of_section(Some(8), false), Tab::OpenSettings);
        assert_eq!(Tab::ALL.len(), 9);
    }
}
