//! Which HUDs belong to a Wardrobe item (docs/WARDROBE.md, section 8). Five
//! rules in order, the first that finds something wins; the user's links
//! and exclusions then correct the result. Wearing them is the caller's
//! (`ui/inventory/wardrobe.rs`, `wear_huds`).

use super::categories::ASSET_OBJECT;
use super::matching::{fold, hud_stem, is_link, names_hud};
use super::store::Account;
use aurora_net::inventory::InvItem;
use std::collections::HashMap;
use uuid::Uuid;

/// The HUD attachment points (ATTACHMENT_ID_HUD_*: 31 to 38).
pub fn hud_point(point: u8) -> bool {
    (31..=38).contains(&point)
}

/// What the rules read around the items of one folder, sorted out once for
/// all of them: a folder of thousands of clothes is common, and each item
/// looking through all the others would hold the frame for seconds.
pub struct Around<'a> {
    /// The objects of the folder, and those of its `HUD` or `HUDs`
    /// subfolder.
    siblings: &'a [&'a InvItem],
    hud_folder: &'a [&'a InvItem],
    /// The folder holds one product: one creator, and one item once its
    /// copies and its HUDs are set aside.
    one_product: bool,
    /// The HUDs of the folder by what their name says they are for.
    by_stem: HashMap<String, Vec<Uuid>>,
    /// The objects with HUD in their name, the subfolder's after the
    /// folder's own, and those worn on a HUD point before.
    named: Vec<Uuid>,
    remembered: Vec<Uuid>,
}

impl<'a> Around<'a> {
    pub fn new(siblings: &'a [&'a InvItem], hud_folder: &'a [&'a InvItem], one_product: bool, account: &Account) -> Self {
        let mut by_stem: HashMap<String, Vec<Uuid>> = HashMap::new();
        for object in objects(siblings) {
            if let Some(stem) = hud_stem(&object.name) {
                by_stem.entry(stem).or_default().push(object.id);
            }
        }
        Around {
            siblings,
            hud_folder,
            one_product,
            by_stem,
            named: objects(siblings)
                .chain(objects(hud_folder))
                .filter(|o| names_hud(&o.name))
                .map(|o| o.id)
                .collect(),
            remembered: objects(siblings)
                .filter(|o| account.worn_huds.contains(&o.id))
                .map(|o| o.id)
                .collect(),
        }
    }
}

/// Which rule found the HUDs, for the tests and the Dev Toolbox.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    Card,
    SameName,
    InFolder,
    Remembered,
    User,
    None,
}

fn objects<'a>(items: &'a [&'a InvItem]) -> impl Iterator<Item = &'a InvItem> {
    items.iter().copied().filter(|o| o.asset_type == ASSET_OBJECT && !is_link(o))
}

/// The HUD items of `item`, and the rule that found them. `declared`: the
/// HUD names the item's card declares (`hud-for`).
pub fn huds_of(item: &InvItem, around: &Around, declared: &[String], account: &Account) -> (Vec<Uuid>, Rule) {
    let excluded = account.hud_excluded.get(&item.id).map(Vec::as_slice).unwrap_or_default();
    let linked = account.hud_links.get(&item.id).map(Vec::as_slice).unwrap_or_default();
    // a HUD has no HUD of its own, one known by where it was worn neither
    let mut found: Vec<Uuid> = Vec::new();
    let mut rule = Rule::None;
    if !names_hud(&item.name) && !account.worn_huds.contains(&item.id) {
        let others = |ids: &[Uuid]| -> Vec<Uuid> { ids.iter().copied().filter(|id| *id != item.id).collect() };
        for step in [Rule::Card, Rule::SameName, Rule::InFolder, Rule::Remembered] {
            found = match step {
                Rule::Card if !declared.is_empty() => objects(around.siblings)
                    .chain(objects(around.hud_folder))
                    .filter(|o| {
                        let lower = o.name.trim().to_lowercase();
                        o.id != item.id
                            && declared
                                .iter()
                                .any(|d| d.trim().to_lowercase() == lower || fold(d) == fold(&o.name))
                    })
                    .map(|o| o.id)
                    .collect(),
                Rule::SameName => around.by_stem.get(&fold(&item.name)).map(|ids| others(ids)).unwrap_or_default(),
                Rule::InFolder if around.one_product => others(&around.named),
                Rule::Remembered if around.one_product => others(&around.remembered),
                _ => Vec::new(),
            };
            if !found.is_empty() {
                rule = step;
                break;
            }
        }
    }
    found.retain(|id| !excluded.contains(id));
    if found.is_empty() && rule != Rule::None {
        rule = Rule::None;
    }
    for id in linked {
        if !found.contains(id) {
            found.push(*id);
            if rule == Rule::None {
                rule = Rule::User;
            }
        }
    }
    (found, rule)
}

/// The kind of a HUD as its name tells it, for the "N HUDs" menu: what the
/// HUD's name adds to the item's ("Sora head HUD – Emotes" → "Emotes").
pub fn kind(hud_name: &str, item_name: &str) -> Option<String> {
    let item: Vec<String> = fold(item_name).split(' ').map(str::to_owned).collect();
    let cleaned: String = hud_name
        .chars()
        .map(|c| if c.is_alphanumeric() || c == ' ' { c } else { ' ' })
        .collect();
    let rest: Vec<&str> = cleaned
        .split_whitespace()
        .filter(|w| {
            let lower = w.to_lowercase();
            lower != "hud"
                && lower != "huds"
                && !item.contains(&lower)
                && !lower.chars().all(|c| c.is_ascii_digit())
                && !(lower.starts_with('v') && lower[1..].chars().all(|c| c.is_ascii_digit()) && lower.len() > 1)
        })
        .collect();
    (!rest.is_empty()).then(|| rest.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(id: u128, name: &str) -> InvItem {
        InvItem {
            id: Uuid::from_u128(id),
            name: name.into(),
            asset_type: ASSET_OBJECT,
            ..InvItem::default()
        }
    }

    fn around(
        siblings: &[&InvItem],
        hud_folder: &[&InvItem],
        one_product: bool,
        declared: &[String],
        item: &InvItem,
        account: &Account,
    ) -> (Vec<Uuid>, Rule) {
        huds_of(item, &Around::new(siblings, hud_folder, one_product, account), declared, account)
    }

    /// Two HUDs worn before, without the word in their names, are not each
    /// other's: both would leave the grid.
    #[test]
    fn worn_huds_are_not_each_others() {
        let (controller, panel) = (object(1, "Controller"), object(2, "Eye panel"));
        let mut account = Account::default();
        account.worn_huds.extend([controller.id, panel.id]);
        let all = [&controller, &panel];
        for item in all {
            assert_eq!(around(&all, &[], true, &[], item, &account), (vec![], Rule::None));
        }
    }

    /// Each item of a folder of many finds its own HUD and no other's.
    #[test]
    fn a_big_folder_gives_each_item_its_own_hud() {
        // (a name of letters alone: a number reads as an edition)
        let named = |n: u128| -> String { (0..3).map(|place| char::from(b'a' + (n / 26u128.pow(place) % 26) as u8)).collect() };
        let items: Vec<InvItem> = (0..3000u128)
            .flat_map(|n| {
                [
                    object(2 * n + 1, &format!("Dress x{}", named(n))),
                    object(2 * n + 2, &format!("Dress x{} HUD", named(n))),
                ]
            })
            .collect();
        let all: Vec<&InvItem> = items.iter().collect();
        let account = Account::default();
        let folder = Around::new(&all, &[], false, &account);
        for pair in items.chunks(2) {
            let (found, rule) = huds_of(&pair[0], &folder, &[], &account);
            assert!(
                found == [pair[1].id] && rule == Rule::SameName,
                "{}: {} found",
                pair[0].name,
                found.len()
            );
        }
    }

    #[test]
    fn the_rules_apply_in_order() {
        let head = object(1, "Sora head v3");
        let named = object(2, "Sora head [HUD]");
        let other = object(3, "Emotes HUD");
        let sub = object(4, "Skin applier HUD");
        let worn = object(5, "Controller");
        let all = [&head, &named, &other, &worn];
        let subfolder = [&sub];
        let mut account = Account::default();
        account.worn_huds.insert(worn.id);

        // 1. the card's line wins, even over the same name
        let declared = vec!["Emotes HUD".to_owned()];
        assert_eq!(
            around(&all, &subfolder, true, &declared, &head, &account),
            (vec![other.id], Rule::Card)
        );
        // 2. the same name plus HUD
        assert_eq!(
            around(&all, &subfolder, true, &[], &head, &account),
            (vec![named.id], Rule::SameName)
        );
        // 3. HUD in the name, the folder and its HUD subfolder, one product only
        let rest = [&head, &other, &worn];
        assert_eq!(
            around(&rest, &subfolder, true, &[], &head, &account),
            (vec![other.id, sub.id], Rule::InFolder)
        );
        assert_eq!(around(&rest, &subfolder, false, &[], &head, &account), (vec![], Rule::None));
        // 4. remembered: worn on a HUD point before
        let last = [&head, &worn];
        assert_eq!(around(&last, &[], true, &[], &head, &account), (vec![worn.id], Rule::Remembered));
        assert_eq!(around(&last, &[], true, &[], &head, &Account::default()), (vec![], Rule::None));
    }

    #[test]
    fn the_same_name_ignores_case_brackets_dashes_and_versions() {
        let head = object(1, "Sora Head");
        for name in [
            "Sora head [HUD]",
            "sora head HUD",
            "Sora head (HUD)",
            "Sora head – HUD",
            "SORA HEAD - HUD v2.1",
        ] {
            let hud = object(2, name);
            let all = [&head, &hud];
            assert_eq!(
                around(&all, &[], false, &[], &head, &Account::default()).1,
                Rule::SameName,
                "{name}"
            );
        }
        let hud = object(2, "Sora body HUD");
        let all = [&head, &hud];
        assert_eq!(around(&all, &[], false, &[], &head, &Account::default()).1, Rule::None);
    }

    #[test]
    fn the_users_choice_corrects_the_rules() {
        let head = object(1, "Sora head");
        let hud = object(2, "Sora head HUD");
        let extra = object(3, "Lash controller");
        let all = [&head, &hud, &extra];
        let mut account = Account::default();
        account.hud_excluded.insert(head.id, vec![hud.id]);
        assert_eq!(around(&all, &[], false, &[], &head, &account), (vec![], Rule::None));
        account.hud_links.insert(head.id, vec![extra.id]);
        assert_eq!(around(&all, &[], false, &[], &head, &account), (vec![extra.id], Rule::User));
        // a HUD has no HUD of its own
        assert_eq!(around(&all, &[], true, &[], &hud, &Account::default()), (vec![], Rule::None));
    }

    #[test]
    fn a_huds_kind_is_what_its_name_adds() {
        assert_eq!(kind("Sora head HUD – Emotes", "Sora head").as_deref(), Some("Emotes"));
        assert_eq!(kind("Sora head [HUD] v2", "Sora head"), None);
        assert_eq!(kind("Colours HUD", "Band tee").as_deref(), Some("Colours"));
        assert!(hud_point(31) && hud_point(38) && !hud_point(30) && !hud_point(39));
    }
}
