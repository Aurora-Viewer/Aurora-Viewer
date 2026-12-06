use super::*;
use crate::world::appearance::folder_links;
use crate::world::inventory::actions::demo_mutate;

const AGENT: u128 = 1;
const MY_OUTFITS: u128 = 700;
const CURRENT_OUTFIT: u128 = 701;
const NEUROLAB: u128 = 704;
const SPARE_ATTACHMENT: u128 = 723;

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

/// The demo wardrobe: outfits 702 to 705 in My Outfits, linking 710 to 723.
fn demo() -> Inventory {
    let mut inv = Inventory {
        owner: id(AGENT),
        ..Default::default()
    };
    crate::world::appearance::seed_demo(&mut inv, id(AGENT));
    inv
}

fn targets(inv: &Inventory, outfit: Uuid) -> Vec<Uuid> {
    let mut targets: Vec<_> = folder_links(inv, outfit).into_iter().map(|link| link.target).collect();
    targets.sort();
    targets
}

#[test]
fn a_duplicate_copies_every_item_the_outfit_links_to() {
    let inv = demo();
    let links = targets(&inv, id(NEUROLAB));

    let duplicate = plan(&inv, id(NEUROLAB), "Neurolab copy").unwrap();
    assert_eq!(duplicate.copied, links.len());
    assert_eq!(duplicate.linked, 0);

    // The copies are of the originals, never of the links.
    let mut copied: Vec<_> = duplicate.change.copies.iter().map(|copy| copy.item).collect();
    copied.sort();
    assert_eq!(copied, links);

    // They all go into one new outfit, next to the first.
    let [
        Operation::Folder {
            id: new,
            parent,
            name,
            type_default,
        },
    ] = duplicate.change.operations.as_slice()
    else {
        panic!("one new folder: {:?}", duplicate.change.operations);
    };
    assert_eq!(
        (*parent, name.as_str(), *type_default),
        (id(MY_OUTFITS), "Neurolab copy", FT_OUTFIT)
    );
    assert!(duplicate.change.copies.iter().all(|copy| copy.parent == *new));
}

#[test]
fn a_no_copy_item_stays_linked() {
    let mut inv = demo();
    let item = inv.items.get_mut(&id(SPARE_ATTACHMENT)).unwrap();
    item.owner_mask &= !rules::COPY;

    let duplicate = plan(&inv, id(NEUROLAB), "Neurolab copy").unwrap();
    assert!(!duplicate.change.copies.iter().any(|copy| copy.item == id(SPARE_ATTACHMENT)));
    assert_eq!(duplicate.linked, 1);
    let linked: Vec<_> = duplicate
        .change
        .operations
        .iter()
        .filter_map(|op| match op {
            Operation::Links { links, .. } => Some(links[0].target),
            _ => None,
        })
        .collect();
    assert_eq!(linked, vec![id(SPARE_ATTACHMENT)]);
}

#[test]
fn the_duplicate_is_an_outfit_of_its_own() {
    let mut inv = demo();
    let duplicate = plan(&inv, id(NEUROLAB), "Neurolab copy").unwrap();
    let Operation::Folder { id: new, .. } = duplicate.change.operations[0] else {
        panic!("a new folder first");
    };
    demo_mutate(&mut inv, id(AGENT), duplicate.change).unwrap();

    let folder = &inv.folders[&new];
    assert_eq!(folder.info.type_default, FT_OUTFIT);
    assert_eq!(folder.info.parent, id(MY_OUTFITS));
}

#[test]
fn only_an_own_outfit_is_duplicated() {
    let inv = demo();
    assert!(allowed(&inv, id(NEUROLAB)));
    assert!(!allowed(&inv, id(MY_OUTFITS)), "not an outfit");
    assert!(!allowed(&inv, id(CURRENT_OUTFIT)), "the Current Outfit");
    assert!(plan(&inv, id(CURRENT_OUTFIT), "x").is_err());
}

#[test]
fn the_name_says_it_is_a_copy() {
    assert_eq!(name("Neurolab"), "Neurolab copy");
    assert_eq!(name("  "), crate::text_validation::default_name("inventory-new-outfit"));
}
