// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsareasearch.cpp, newview/fsareasearch.h
//     Copyright (c) 2012 Techwolf Lupindo
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FIRE-15755, permission and agent
//     parcel filters)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Prepared, virtualized results. Text normalization and ordering run in parallel.
//! Matching follows FSAreaSearch::matchObject (indra/newview/fsareasearch.cpp;
//! originally LGPL 2.1). Compiled filters survive live snapshot replacements.
use rayon::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};
use uuid::Uuid;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) enum Column {
    #[default]
    Distance,
    Name,
    Owner,
    Description,
    Price,
    Group,
    Creator,
    LastOwner,
    LandImpact,
    PrimCount,
}
impl Column {
    /// As the settings keep them, and as the tables show them.
    pub const ALL: [Self; 10] = [
        Self::Distance,
        Self::Name,
        Self::Description,
        Self::Price,
        Self::LandImpact,
        Self::PrimCount,
        Self::Owner,
        Self::Group,
        Self::Creator,
        Self::LastOwner,
    ];
    /// Left to right: the name first, kept in view.
    pub const SHOWN: [Self; 10] = [
        Self::Name,
        Self::Distance,
        Self::LandImpact,
        Self::Owner,
        Self::Description,
        Self::Price,
        Self::PrimCount,
        Self::Group,
        Self::Creator,
        Self::LastOwner,
    ];

    /// Its place in the settings.
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|c| *c == self).unwrap_or(0)
    }

    pub fn numeric(self) -> bool {
        matches!(self, Self::Distance | Self::Price | Self::LandImpact | Self::PrimCount)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Distance => aurora_i18n::tr!("area-search-range"),
            Self::Name => aurora_i18n::tr!("inspect-col-item"),
            Self::Owner => aurora_i18n::tr!("inspect-col-owner"),
            Self::Description => aurora_i18n::tr!("inspect-col-description"),
            Self::Price => aurora_i18n::tr!("area-search-price"),
            Self::Group => aurora_i18n::tr!("area-search-group"),
            Self::Creator => aurora_i18n::tr!("inspect-col-creator"),
            Self::LastOwner => aurora_i18n::tr!("area-search-last-owner"),
            Self::LandImpact => aurora_i18n::tr!("area-search-land-impact"),
            Self::PrimCount => aurora_i18n::tr!("area-search-prim-count"),
        }
    }
}

pub(crate) use crate::settings::area_search::Filters;

/// A distance: to a tenth while it is under ten metres.
pub(super) fn metres(distance: f32) -> String {
    let digits = usize::from(distance < 9.95);
    aurora_i18n::tr!("area-search-metres", n = aurora_i18n::number(f64::from(distance), digits))
}

/// What a vendor paid through a script asks: its lowest amount, and whether
/// it offers others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PayPrice {
    pub amount: i32,
    pub several: bool,
}

#[derive(Clone, Default)]
pub(crate) struct Row {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    pub owner: String,
    pub creator: String,
    pub last_owner: String,
    pub last_owner_id: Uuid,
    pub owner_mask: u32,
    pub attachment: bool,
    pub media: bool,
    pub probe: bool,
    pub click_action: u8,
    pub land_impact: Option<f32>,
    pub prim_count: u32,
    pub owner_id: Uuid,
    pub creator_id: Uuid,
    pub group: String,
    pub group_id: Uuid,
    pub distance: f32,
    /// Well above or below the agent: another platform of the sky.
    pub other_level: bool,
    /// It takes payment, or a click on it buys: known before its name.
    pub seller: bool,
    /// The sale price of an object to buy.
    pub price: Option<i32>,
    /// The set price of an object to pay, None for a tip jar.
    pub pay: Option<PayPrice>,
    /// It may be for sale, its price is not known yet: a vendor that has not
    /// answered, or an object whose sale has not come with its name.
    pub pay_waiting: bool,
    pub flags: u32,
    pub on_parcel: bool,
    pub child: bool,
    pub mine: bool,
    pub loaded: bool,
    /// RLVa `@shownames`: a resident is found by the name the columns show
    /// and nothing else (`name_matches` of FSAreaSearch::matchObject stops
    /// at the shown string under the restriction), so not by their id.
    pub names_hidden: bool,
    keys: [String; 11],
}
impl Row {
    pub fn cell(&self, column: Column) -> String {
        match column {
            Column::Distance => metres(self.distance),
            Column::Name => {
                if self.loaded {
                    self.name.clone()
                } else {
                    aurora_i18n::tr!("common-loading-2").into()
                }
            }
            Column::Description => self.description.clone(),
            Column::Group => self.group.clone(),
            Column::Creator => self.creator.clone(),
            Column::LastOwner => self.last_owner.clone(),
            Column::LandImpact => self.land_impact_text(),
            Column::PrimCount => aurora_i18n::integer(i64::from(self.prim_count)),
            Column::Owner => self.owner.clone(),
            Column::Price if self.awaits_price() => "…".to_owned(),
            Column::Price => {
                let price = self.lowest_price();
                if self.asks_from() {
                    aurora_i18n::tr!("area-search-from-price", price = price)
                } else {
                    price
                }
            }
        }
    }
    /// What it costs, bought or paid: what the filter, the sort and the lists
    /// of what is for sale go by.
    pub fn asks(&self) -> Option<i32> {
        self.price.or(self.pay.map(|p| p.amount))
    }

    /// No price to show yet, one may come.
    pub fn awaits_price(&self) -> bool {
        self.pay_waiting && self.asks().is_none()
    }

    /// Listed as for sale: it has a price, and what is at 0 only when asked for.
    pub fn for_sale(&self, f: &Filters) -> bool {
        self.asks().is_some_and(|n| n > 0 || f.shows_free())
    }

    /// What the "For sale" filter keeps. A vendor stays listed until its price
    /// says whether it belongs, so that the list does not empty and fill again.
    fn passes_sale(&self, f: &Filters) -> bool {
        self.awaits_price() || self.for_sale(f) && self.asks().is_some_and(|p| p >= f.min_price && p <= f.max_price)
    }

    /// `asks`, written out, empty without a price.
    pub fn lowest_price(&self) -> String {
        self.asks().map_or_else(String::new, |n| format!("{} {n}", aurora_i18n::currency()))
    }

    /// It has other prices, higher than `asks`.
    pub fn asks_from(&self) -> bool {
        self.price.is_none() && self.pay.is_some_and(|p| p.several)
    }

    /// Whole as a rule: the region rounds what it counts.
    pub fn land_impact_text(&self) -> String {
        self.land_impact
            .map_or_else(|| "…".into(), |n| aurora_i18n::integer(n.round() as i64))
    }

    /// A group owns it.
    pub fn group_owned(&self) -> bool {
        !self.group_id.is_nil() && self.owner_id == self.group_id
    }

    fn normalize(&mut self) {
        let resident = |id: Uuid| if self.names_hidden { String::new() } else { id.to_string() };
        self.keys = [
            self.name.to_lowercase(),
            self.description.to_lowercase(),
            self.owner.to_lowercase(),
            self.creator.to_lowercase(),
            self.group.to_lowercase(),
            self.id.to_string(),
            resident(self.owner_id),
            resident(self.creator_id),
            self.group_id.to_string(),
            self.last_owner.to_lowercase(),
            resident(self.last_owner_id),
        ];
    }
    /// The distance range alone: the chart counts what every other filter keeps.
    fn in_range(&self, f: &Filters) -> bool {
        !f.distance_on || self.distance >= f.min_distance && self.distance <= f.max_distance
    }

    /// Every filter but the distance range.
    fn matches(&self, f: &Filters, patterns: &[Option<fancy_regex::Regex>], limit: &AtomicBool) -> bool {
        // A failed expression invalidates the batch. Other workers can stop
        // before repeating the same expensive failure on every remaining row.
        if limit.load(Ordering::Relaxed) {
            return false;
        }
        (!f.parcel_only || self.on_parcel)
            && (f.children || !self.child)
            && (!f.mine || self.mine)
            && (f.include_attachments || !self.attachment)
            && (!f.only_attachments || self.attachment)
            && (!f.sale || self.passes_sale(f))
            && (!f.locked || (self.loaded && self.owner_mask & aurora_net::build::perm::MOVE == 0))
            && (!f.copy || self.owner_mask & aurora_net::build::perm::COPY != 0)
            && (!f.modify || self.owner_mask & aurora_net::build::perm::MODIFY != 0)
            && (!f.transfer || self.owner_mask & aurora_net::build::perm::TRANSFER != 0)
            && (!f.media || self.media)
            && (!f.probe || self.probe)
            && (!f.exclude_probes || !self.probe)
            && (!f.exclude_locked || (self.loaded && self.owner_mask & aurora_net::build::perm::MOVE != 0))
            && (!f.exclude_phantom || self.flags & (1 << 10) == 0)
            && (!f.exclude_media || !self.media)
            && (!f.exclude_sale || self.asks().is_none())
            && (!f.exclude_physical || self.flags & 1 == 0)
            && (!f.exclude_temporary || self.flags & (1 << 29) == 0)
            && match f.click_action {
                0 => true,
                1 => self.flags & (1 << 7) != 0 || self.click_action != 0,
                2 => self.flags & (1 << 7) != 0,
                n => self.click_action == n - 2,
            }
            && (!f.physical || self.flags & 1 != 0)
            && (!f.phantom || self.flags & (1 << 10) != 0)
            && (!f.temporary || self.flags & (1 << 29) != 0)
            && (f.query.is_empty() || self.keys.iter().any(|s| s.contains(&f.query)))
            && if f.regex {
                // FSAreaSearch::matchObject uses case-sensitive whole-field regex matching.
                [
                    &self.name,
                    &self.description,
                    &self.owner,
                    &self.creator,
                    &self.group,
                    &self.last_owner,
                ]
                .iter()
                .zip(patterns)
                .all(|(text, pattern)| {
                    pattern.as_ref().is_none_or(|r| match r.is_match(text) {
                        Ok(matched) => matched,
                        Err(_) => {
                            limit.store(true, Ordering::Relaxed);
                            false
                        }
                    })
                })
            } else {
                self.keys[0].contains(&f.name)
                    && self.keys[1].contains(&f.description)
                    && (self.keys[2].contains(&f.owner) || self.keys[6].contains(&f.owner))
                    && (self.keys[3].contains(&f.creator) || self.keys[7].contains(&f.creator))
                    && (self.keys[4].contains(&f.group) || self.keys[8].contains(&f.group))
                    && (self.keys[9].contains(&f.last_owner) || self.keys[10].contains(&f.last_owner))
            }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn area_search_lists_vendors_with_a_set_price_among_what_is_for_sale() {
        let pay = |amount, several| Some(PayPrice { amount, several });
        let mut rows: Vec<Row> = (1..=5).map(|i| row(i, "Object", i as f32)).collect();
        rows[0].price = Some(50);
        rows[1].pay = pay(20, false);
        rows[2].pay = pay(300, true);
        // 4: a tip jar, 5: a vendor that has not answered yet
        rows[4].pay_waiting = true;
        let mut table = Table::default();
        table.replace(rows);
        table.sort = Column::Price;
        table.filters.sale = true;
        assert_eq!(ids(&mut table), [2, 1, 3, 5], "by price, bought or paid, then what may have one");
        table.sort_by(Column::Price);
        assert_eq!(ids(&mut table), [3, 1, 2, 5], "still last the other way round");
        table.sort_by(Column::Price);
        assert_eq!(table.rows[4].cell(Column::Price), "…");
        table.filters.min_price = 30;
        table.filters.max_price = 60;
        assert_eq!(ids(&mut table), [1, 5], "whatever it will ask");
        // it answers: too high, or it is a tip jar
        table.rows[4].pay = pay(90, false);
        table.rows[4].pay_waiting = false;
        table.dirty = true;
        assert_eq!(ids(&mut table), [1]);
        table.rows[4].pay = None;
        table.dirty = true;
        assert_eq!(ids(&mut table), [1]);
        table.filters = Filters {
            exclude_sale: true,
            ..Default::default()
        };
        assert_eq!(ids(&mut table), [4, 5]);

        let currency = aurora_i18n::currency();
        assert_eq!(table.rows[1].cell(Column::Price), format!("{currency} 20"));
        let from = aurora_i18n::tr!("area-search-from-price", price = format!("{currency} 300"));
        assert_eq!(table.rows[2].cell(Column::Price), from);
        assert_eq!(table.rows[3].cell(Column::Price), "");
        // an object to buy keeps its own price
        table.rows[0].pay = pay(5, true);
        assert_eq!(table.rows[0].cell(Column::Price), format!("{currency} 50"));
    }

    #[test]
    fn area_search_lists_what_is_for_sale_at_0_only_when_asked() {
        let mut rows: Vec<Row> = (1..=3).map(|i| row(i, "Object", i as f32)).collect();
        rows[0].price = Some(0);
        rows[1].price = Some(10);
        let mut table = Table::default();
        table.replace(rows);
        assert_eq!(ids(&mut table), [1, 2, 3], "every object without the filter");
        table.filters.sale = true;
        assert_eq!(ids(&mut table), [2]);
        table.filters.show_free = true;
        assert_eq!(ids(&mut table), [1, 2]);
        table.filters.min_price = 1;
        assert_eq!(ids(&mut table), [2], "the lowest price still counts");
        table.filters = Filters {
            sale: true,
            max_price: 0,
            ..Default::default()
        };
        assert_eq!(ids(&mut table), [1], "up to 0");
        // something at 0 is for sale all the same
        table.filters = Filters {
            exclude_sale: true,
            ..Default::default()
        };
        assert_eq!(ids(&mut table), [3]);
    }

    #[test]
    fn area_search_matches_group_last_owner_and_whole_field_regex() {
        let mut table = Table::default();
        let mut object = row(1, "Violet Chair", 12.0);
        object.group = "Demo builders".into();
        object.last_owner = "Nova Example".into();
        object.last_owner_id = Uuid::from_u128(999);
        table.replace(vec![object]);
        table.filters.group = "BUILDERS".into();
        table.filters.last_owner = Uuid::from_u128(999).to_string();
        assert_eq!(ids(&mut table), [1]);
        table.filters.group = String::new();
        table.filters.last_owner = "Nova .*".into();
        table.filters.name = "Violet (Chair|Lamp)".into();
        table.filters.regex = true;
        assert_eq!(ids(&mut table), [1]);
        table.filters.name = "Chair".into();
        assert!(ids(&mut table).is_empty(), "regex matches the complete field");
        table.filters.name = "violet .*".into();
        assert!(ids(&mut table).is_empty(), "Legacy regex is case sensitive");
        table.filters.name = "(".into();
        assert!(ids(&mut table).is_empty());
        assert!(table.regex_error.is_some());
        table.filters.name = "Violet .*".into();
        assert_eq!(ids(&mut table), [1]);
        assert!(table.regex_error.is_none());
    }

    #[test]
    fn area_search_permissions_ranges_media_clicks_and_exclusions_intersect() {
        let mut table = Table::default();
        let mut object = row(1, "Cabinet", 12.0);
        object.owner_mask = aurora_net::build::perm::COPY | aurora_net::build::perm::MODIFY | aurora_net::build::perm::TRANSFER;
        object.flags = 1 | (1 << 7) | (1 << 10) | (1 << 29);
        object.price = Some(25);
        object.media = true;
        object.probe = true;
        object.attachment = true;
        table.replace(vec![object]);
        table.filters = Filters {
            locked: true,
            copy: true,
            modify: true,
            transfer: true,
            media: true,
            probe: true,
            include_attachments: true,
            only_attachments: true,
            physical: true,
            phantom: true,
            temporary: true,
            sale: true,
            min_price: 25,
            max_price: 25,
            distance_on: true,
            min_distance: 12.0,
            max_distance: 12.0,
            click_action: 2,
            ..Default::default()
        };
        assert_eq!(ids(&mut table), [1]);
        table.filters.exclude_physical = true;
        assert!(ids(&mut table).is_empty());
        table.filters.exclude_physical = false;
        table.filters.exclude_temporary = true;
        assert!(ids(&mut table).is_empty());
        table.filters.exclude_temporary = false;
        table.filters.exclude_probes = true;
        assert!(ids(&mut table).is_empty());
        table.filters.exclude_probes = false;
        table.filters.min_price = 26;
        assert!(ids(&mut table).is_empty());
        table.filters.min_price = 25;
        table.filters.click_action = 3;
        assert!(ids(&mut table).is_empty(), "touch handler is not Sit");
    }
    #[test]
    fn area_search_keeps_precise_distance_and_numeric_new_columns() {
        let mut table = Table::default();
        let mut near = row(1, "Near", 12.1);
        near.land_impact = Some(12.0);
        near.prim_count = 20;
        let mut far = row(2, "Far", 12.9);
        far.land_impact = Some(2.0);
        far.prim_count = 3;
        table.replace(vec![near, far]);
        table.filters.distance_on = true;
        table.filters.min_distance = 12.2;
        table.filters.max_distance = 12.9;
        assert_eq!(ids(&mut table), [2], "retain precise distance rather than truncating metres");
        table.filters.distance_on = false;
        table.sort = Column::LandImpact;
        table.dirty = true;
        assert_eq!(ids(&mut table), [2, 1]);
        table.sort = Column::PrimCount;
        table.dirty = true;
        assert_eq!(ids(&mut table), [2, 1]);
        for click in 1..=7 {
            table.rows[0].click_action = click;
            table.filters.click_action = click + 2;
            table.dirty = true;
            assert_eq!(ids(&mut table), [1]);
        }
    }
    #[test]
    fn area_search_regex_updates_with_live_metadata_and_retains_parse_errors_until_corrected() {
        let mut table = Table::default();
        table.filters.regex = true;
        table.filters.owner = "Nova .*".into();
        let mut object = row(1, "Chair", 1.0);
        table.replace(vec![object.clone()]);
        assert!(ids(&mut table).is_empty());
        object.owner = "Nova Example".into();
        table.replace(vec![object.clone()]);
        assert_eq!(ids(&mut table), [1], "the cached expression sees new metadata");
        table.filters.owner = "(".into();
        assert!(ids(&mut table).is_empty());
        assert!(table.regex_error.is_some());
        table.replace(vec![object]);
        assert!(ids(&mut table).is_empty());
        assert!(table.regex_error.is_some(), "a new snapshot cannot discard a parse error");
        table.filters.owner = "Nova .*".into();
        assert_eq!(ids(&mut table), [1]);
        assert!(table.regex_error.is_none());
    }

    #[test]
    fn area_search_regex_limit_cancels_remaining_matches_and_recovers_on_edit() {
        let mut table = Table::default();
        // A literal c exists, so the engine's literal prefilter cannot avoid
        // the ambiguous alternatives; the final ! makes a whole match fail.
        let text = format!("{}c!", "ab".repeat(28));
        table.replace((1..=128).map(|id| row(id, &text, 1.0)).collect());
        table.filters.regex = true;
        table.filters.name = "(?i)(a|b|ab)*(?>c)".into();
        assert!(ids(&mut table).is_empty());
        assert_eq!(table.regex_error.as_deref(), Some(aurora_i18n::tr!("area-search-regex-limit")));
        let cancelled = AtomicBool::new(true);
        assert!(
            !table.rows[0].matches(&Filters::default(), &[], &cancelled),
            "a cancelled worker skips remaining rows"
        );
        table.filters.name = ".*".into();
        assert_eq!(ids(&mut table).len(), 128);
        assert!(table.regex_error.is_none());
    }
    fn row(id: u128, name: &str, distance: f32) -> Row {
        Row {
            id: Uuid::from_u128(id),
            name: name.into(),
            distance,
            loaded: true,
            ..Default::default()
        }
    }
    fn ids(t: &mut Table) -> Vec<u128> {
        t.prepare();
        t.visible.iter().map(|i| t.rows[*i].id.as_u128()).collect()
    }

    #[test]
    fn area_search_combines_case_insensitive_fields_and_late_identity_replies() {
        let mut t = Table::default();
        let mut a = row(1, "Violet Chair", 12.0);
        a.description = "A quiet seat".into();
        a.owner_id = Uuid::from_u128(123);
        a.creator_id = Uuid::from_u128(456);
        a.group = "Demo builders".into();
        t.replace(vec![a.clone(), row(2, "Lamp", 3.0)]);
        t.filters.query = "  BUILDERS ".into();
        t.filters.name = "CHAIR".into();
        t.filters.description = "quiet".into();
        assert_eq!(ids(&mut t), [1]);
        t.filters.owner = "nova".into();
        assert!(ids(&mut t).is_empty());
        a.owner = "Nova Example".into();
        a.creator = "Tess Example".into();
        t.replace(vec![a.clone()]);
        t.filters.creator = " tess ".into();
        assert_eq!(ids(&mut t), [1], "late name replies affect hidden rows too");
        t.filters.owner = a.owner_id.to_string();
        assert_eq!(ids(&mut t), [1]);
        t.filters.query = a.id.to_string();
        assert_eq!(ids(&mut t), [1]);
    }

    #[test]
    fn area_search_filters_parcel_flags_distance_sale_and_linked_prims_together() {
        let mut t = Table::default();
        let mut a = row(1, "Chair", 12.0);
        a.on_parcel = true;
        a.mine = true;
        a.price = Some(25);
        a.flags = 1 | (1 << 10) | (1 << 29);
        let mut child = a.clone();
        child.id = Uuid::from_u128(2);
        child.child = true;
        t.replace(vec![a.clone(), child, row(3, "Outside", 1.0)]);
        t.filters = Filters {
            parcel_only: true,
            mine: true,
            sale: true,
            physical: true,
            phantom: true,
            temporary: true,
            distance_on: true,
            max_distance: 12.0,
            ..Default::default()
        };
        assert_eq!(ids(&mut t), [1]);
        t.filters.children = true;
        assert_eq!(ids(&mut t), [1, 2]);
        t.filters.max_distance = 11.0;
        assert!(ids(&mut t).is_empty());
        t.filters = Filters::default();
        assert_eq!(ids(&mut t), [3, 1]);
        t.replace(Vec::new());
        assert!(ids(&mut t).is_empty(), "removed objects leave the results");
    }

    #[test]
    fn area_search_asks_the_price_of_what_every_other_filter_keeps() {
        let mut t = Table::default();
        assert!(!t.kept_but_for_price()(&row(1, "Hat", 1.0)), "nothing prepared yet");
        let mut rows: Vec<_> = (1..=6).map(|i| row(i, "Hat", i as f32)).collect();
        rows[1].name = "Chair".into();
        rows[2].pay = Some(PayPrice {
            amount: 900,
            several: false,
        });
        rows[4].owner_id = Uuid::from_u128(77);
        t.replace(rows);
        t.filters = Filters {
            sale: true,
            max_price: 100,
            name: "HAT".into(),
            distance_on: true,
            max_distance: 5.0,
            ..Default::default()
        };
        let kept = |t: &mut Table| -> Vec<u128> {
            t.prepare();
            let kept = t.kept_but_for_price();
            t.rows.iter().filter(|r| kept(r)).map(|r| r.id.as_u128()).collect()
        };
        assert_eq!(kept(&mut t), [1, 3, 4, 5], "a tip jar and an old price outside the limits too");
        t.filters.sale = false;
        t.filters.exclude_sale = true;
        assert_eq!(kept(&mut t), [1, 3, 4, 5]);
        t.owner = Some(Uuid::from_u128(77));
        assert_eq!(kept(&mut t), [5], "the owner picked");
        t.owner = None;
        t.filters.regex = true;
        t.filters.name = "(".into();
        assert!(kept(&mut t).is_empty(), "no result with an expression that fails");
    }

    #[test]
    fn area_search_orders_numbers_numerically_and_keeps_filters_during_refresh() {
        let mut t = Table::default();
        let mut a = row(1, "Alpha", 20.0);
        a.price = Some(100);
        let mut b = row(2, "zulu", 3.0);
        b.price = Some(20);
        t.replace(vec![a.clone(), b.clone()]);
        assert_eq!(ids(&mut t), [2, 1]);
        t.sort = Column::Price;
        t.dirty = true;
        assert_eq!(ids(&mut t), [2, 1]);
        t.descending = true;
        t.dirty = true;
        assert_eq!(ids(&mut t), [1, 2]);
        t.sort = Column::Name;
        t.descending = false;
        t.dirty = true;
        assert_eq!(ids(&mut t), [1, 2]);
        t.filters.query = "alpha".into();
        t.replace(vec![b, a]);
        assert_eq!(ids(&mut t), [1]);
        assert_eq!(t.sort, Column::Name);
        assert_eq!(t.filters.query, "alpha");
    }
}

/// Compilation depends on filter text and switches, not incoming object data.
struct CompiledFilters {
    normalized: Filters,
    patterns: Vec<Option<fancy_regex::Regex>>,
    error: Option<String>,
}
impl CompiledFilters {
    fn new(source: &Filters) -> Self {
        let mut f = source.clone();
        f.query = f.query.trim().to_lowercase();
        let mut patterns = Vec::new();
        let mut error = None;
        for s in [
            &mut f.name,
            &mut f.description,
            &mut f.owner,
            &mut f.creator,
            &mut f.group,
            &mut f.last_owner,
        ] {
            if f.regex && !s.is_empty() {
                match fancy_regex::RegexBuilder::new(&format!("\\A(?:{s})\\z"))
                    .backtrack_limit(100_000)
                    .build()
                {
                    Ok(pattern) => patterns.push(Some(pattern)),
                    Err(problem) => {
                        error = Some(problem.to_string());
                        patterns.push(None);
                    }
                }
            } else {
                *s = s.trim().to_lowercase();
                patterns.push(None);
            }
        }
        Self {
            normalized: f,
            patterns,
            error,
        }
    }
}

#[derive(Default)]
pub(crate) struct Table {
    pub rows: Vec<Row>,
    pub visible: Vec<usize>,
    pub filters: Filters,
    pub sort: Column,
    pub descending: bool,
    pub pending: usize,
    pub dirty: bool,
    /// Counts the recomputed result lists (the selection is checked once each).
    pub generation: u64,
    pub regex_error: Option<String>,
    /// The owner the list is narrowed to (a click on one of the owners).
    pub owner: Option<Uuid>,
    /// The results before that: the other owners stay to be picked instead.
    pub unpicked: Vec<usize>,
    /// Distances of what every filter but the distance keeps.
    pub distances: Vec<f32>,
    applied: Option<Filters>,
    applied_owner: Option<Uuid>,
    compiled: Option<CompiledFilters>,
}
impl Table {
    pub fn replace(&mut self, mut rows: Vec<Row>) {
        rows.par_iter_mut().for_each(Row::normalize);
        let old = std::mem::replace(&mut self.rows, rows);
        // thousands of rows of a dozen texts each: freed away from the frame
        rayon::spawn(move || drop(old));
        self.dirty = true;
    }
    /// A click on a column's heading: sort on it, or the other way round.
    pub fn sort_by(&mut self, column: Column) {
        self.descending = self.sort == column && !self.descending;
        self.sort = column;
        self.dirty = true;
    }

    /// What is kept by everything but the price: every other filter, the
    /// distance and the owner picked. The results of the last `prepare`
    /// leave out what costs too much or is a tip jar, which may have changed.
    pub fn kept_but_for_price(&self) -> impl Fn(&Row) -> bool + '_ {
        let limit = AtomicBool::new(false);
        let compiled = self.compiled.as_ref().filter(|_| self.regex_error.is_none());
        let compiled = compiled.map(|c| {
            let filters = Filters {
                sale: false,
                exclude_sale: false,
                ..c.normalized.clone()
            };
            (filters, &c.patterns)
        });
        move |r| {
            let Some((filters, patterns)) = &compiled else {
                return false;
            };
            self.owner.is_none_or(|o| r.owner_id == o) && r.in_range(filters) && r.matches(filters, patterns, &limit)
        }
    }

    pub fn prepare(&mut self) {
        if !self.dirty && self.applied.as_ref() == Some(&self.filters) && self.applied_owner == self.owner {
            return;
        }
        if self.applied.as_ref() != Some(&self.filters) || self.compiled.is_none() {
            self.compiled = Some(CompiledFilters::new(&self.filters));
        }
        let Some(compiled) = &self.compiled else {
            return;
        };
        self.regex_error.clone_from(&compiled.error);
        let limit = AtomicBool::new(false);
        let mut kept: Vec<usize> = self
            .rows
            .par_iter()
            .enumerate()
            .filter_map(|(i, r)| (self.regex_error.is_none() && r.matches(&compiled.normalized, &compiled.patterns, &limit)).then_some(i))
            .collect();
        if limit.load(Ordering::Relaxed) {
            self.regex_error = Some(aurora_i18n::tr!("area-search-regex-limit").into());
            kept.clear();
        }
        let rows = &self.rows;
        let picked = |i: &usize| self.owner.is_none_or(|o| rows[*i].owner_id == o);
        self.distances = kept.iter().filter(|i| picked(i)).map(|i| rows[*i].distance).collect();
        kept.retain(|i| rows[*i].in_range(&compiled.normalized));
        self.visible = kept.iter().copied().filter(|i| picked(i)).collect();
        self.unpicked = kept;
        let sort = self.sort;
        let descending = self.descending;
        self.visible.par_sort_unstable_by(|a, b| {
            let (a, b) = (&rows[*a], &rows[*b]);
            let order = match sort {
                Column::Distance => a.distance.total_cmp(&b.distance),
                Column::Price => a.asks().cmp(&b.asks()),
                Column::Name => a.keys[0].cmp(&b.keys[0]),
                Column::Description => a.keys[1].cmp(&b.keys[1]),
                Column::Owner => a.keys[2].cmp(&b.keys[2]),
                Column::Group => a.keys[4].cmp(&b.keys[4]),
                Column::Creator => a.keys[3].cmp(&b.keys[3]),
                Column::LastOwner => a.keys[9].cmp(&b.keys[9]),
                Column::LandImpact => a.land_impact.unwrap_or(-1.0).total_cmp(&b.land_impact.unwrap_or(-1.0)),
                Column::PrimCount => a.prim_count.cmp(&b.prim_count),
            };
            let order = if descending { order.reverse() } else { order };
            // a price still to come goes last both ways
            let waiting = sort == Column::Price && a.awaits_price() != b.awaits_price();
            let order = if waiting { a.awaits_price().cmp(&b.awaits_price()) } else { order };
            order.then(a.id.cmp(&b.id))
        });
        self.applied = Some(self.filters.clone());
        self.applied_owner = self.owner;
        self.dirty = false;
        self.generation += 1;
    }
}
