//! The other names the catalogues give an entry: the words people search
//! with for something that is called differently here. Quick Find
//! (`ui/command_search`) looks them up as `<prefix>-<key>`:
//! `menu-keywords-perf`, `prefs-keywords-ui-options-clock-zone`,
//! `page-keywords-ui-options-shortcuts`.

/// The other names of the entry `key` under `prefix` (comma separated in
/// the catalogue), lower case, in the interface's language and in English:
/// the Second Life names people search with are often English ones.
pub fn keywords(prefix: &str, key: &str) -> Vec<String> {
    let id = format!("{prefix}-{key}");
    let mut out: Vec<String> = Vec::new();
    for text in [aurora_i18n::lookup(&id), aurora_i18n::lookup_in("en", &id)].into_iter().flatten() {
        for k in text.split(',').map(|k| k.trim().to_lowercase()) {
            if !k.is_empty() && !out.contains(&k) {
                out.push(k);
            }
        }
    }
    out
}

/// [`keywords`] of what is labelled `label`, by the key of its text: none
/// for a label not taken from the catalogue as it is.
pub fn label_keywords(prefix: &str, label: &str) -> Vec<String> {
    aurora_i18n::key_of(label).map_or_else(Vec::new, |key| keywords(prefix, key))
}
