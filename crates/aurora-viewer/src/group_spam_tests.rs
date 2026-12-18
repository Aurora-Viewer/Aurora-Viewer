use super::*;

const GROUP: Uuid = Uuid::from_u128(1);
const OTHER: Uuid = Uuid::from_u128(2);

#[test]
fn every_kind_of_region_link_is_spam() {
    for text in [
        "Party now! http://maps.secondlife.com/secondlife/Club%20Sin/128/64/22",
        "come https://maps.secondlife.com/secondlife/Club/1/2/3 now",
        "maps.secondlife.com/secondlife/Club/128/64/22",
        "slurl.com/secondlife/Club/128/64",
        "(secondlife:///app/teleport/Club/128/64/22)",
        "secondlife://Club/128/64",
        "<secondlife:///app/region/Club/128/64/22>",
        "Free gifts at hop://grid.example.org:8002/Mall/128/128/25.",
        "SALE HTTPS://MAPS.SECONDLIFE.COM/secondlife/Club/1/2/3",
    ] {
        assert!(has_region_link(text), "{text}");
    }
}

#[test]
fn other_links_and_plain_text_are_not_spam() {
    for text in [
        "hello everyone",
        "the meeting is in Club at 5",
        "https://example.com/secondlife/Club/1/2/3",
        "secondlife:///app/agent/3d6181b0-6a4b-97ef-18d8-722652995cf1/about",
        "secondlife:///app/group/3d6181b0-6a4b-97ef-18d8-722652995cf1/about",
        "see the wiki: https://wiki.secondlife.com/wiki/Main_Page",
    ] {
        assert!(!has_region_link(text), "{text}");
    }
}

#[test]
fn a_group_follows_the_common_switch_until_its_own_menu_says_otherwise() {
    let mut filter = SpamFilter::default();
    let spam = "secondlife://Club/128/64";
    assert!(!filter.blocks(GROUP, spam), "off by default");

    filter.set_all(true);
    assert!(filter.blocks(GROUP, spam));
    assert!(!filter.blocks(GROUP, "hello"));

    filter.toggle(GROUP);
    assert!(!filter.active(GROUP));
    assert!(filter.active(OTHER));
}

#[test]
fn the_common_switch_sets_every_group_again() {
    let mut filter = SpamFilter::default();
    filter.toggle(GROUP);
    assert!(filter.active(GROUP));

    filter.set_all(true);
    filter.set_all(false);
    assert!(!filter.active(GROUP), "its override is cleared");
    assert!(filter.groups.is_empty());
}

#[test]
fn a_group_switched_back_keeps_no_override() {
    let mut filter = SpamFilter::default();
    filter.toggle(GROUP);
    filter.toggle(GROUP);

    assert!(filter.groups.is_empty());
}
