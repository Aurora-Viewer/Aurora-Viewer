//! Vulpex catalogues (`locales/vulpex/*.ftl`), appended to Aurora's by
//! `build.rs`. The shared catalogue tests (`catalogs.rs`) already walk the
//! combined text; these add what is specific to the fork's files.

const VULPEX: &[(&str, &str)] = &[
    ("en", include_str!("../locales/vulpex/en.ftl")),
    ("en-GB", include_str!("../locales/vulpex/en-GB.ftl")),
    ("fr", include_str!("../locales/vulpex/fr.ftl")),
    ("ja", include_str!("../locales/vulpex/ja.ftl")),
];

/// Every Vulpex key carries one of these prefixes, none of which Aurora uses,
/// so a sync with Aurora never brings a key that collides with ours.
const PREFIXES: &[&str] = &["combat-", "tactical-", "ping-", "allies-", "sharing-", "damage-", "vulpex-"];

fn message_ids(source: &str) -> impl Iterator<Item = (usize, &str)> {
    source.lines().enumerate().filter_map(|(number, line)| {
        let first = line.chars().next()?;
        if !first.is_ascii_alphabetic() {
            return None;
        }
        line.split_once(" =").map(|(id, _)| (number + 1, id.trim()))
    })
}

#[test]
fn vulpex_keys_use_vulpex_prefixes() {
    for (language, source) in VULPEX {
        let stray: Vec<_> = message_ids(source)
            .filter(|(_, id)| !PREFIXES.iter().any(|prefix| id.starts_with(prefix)))
            .collect();
        assert!(
            stray.is_empty(),
            "locales/vulpex/{language}.ftl keys without a Vulpex prefix: {stray:?}"
        );
    }
}

/// Same rule as Aurora's `english_catalog_values_spell_color`, for our file.
#[test]
fn vulpex_english_values_spell_color() {
    let source = VULPEX[0].1;
    let hits: Vec<_> = source
        .lines()
        .enumerate()
        .filter(|(_, line)| {
            let value = match line.split_once(" = ") {
                Some((_, value)) => value,
                None if line.starts_with(' ') || line.starts_with('\t') => line,
                None => return false,
            };
            value.to_ascii_lowercase().contains("colour")
        })
        .map(|(number, _)| number + 1)
        .collect();
    assert!(hits.is_empty(), "locales/vulpex/en.ftl values still spell colour: {hits:?}");
}

#[test]
fn every_vulpex_catalogue_has_its_aurora_catalogue() {
    for (language, vulpex) in VULPEX {
        let bundled = aurora_i18n::SOURCES.iter().find(|(code, _)| code == language);
        let Some((_, bundled)) = bundled else {
            panic!("locales/vulpex/{language}.ftl has no Aurora catalogue");
        };
        assert!(bundled.ends_with(vulpex), "build.rs did not append locales/vulpex/{language}.ftl");
    }
}
