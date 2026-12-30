use aurora_i18n::{changes, currency, key_of, select, set_currency, text};

/// Alone in its process: it changes the symbol and the language.
#[test]
fn a_label_with_a_grid_s_own_currency_keeps_its_key() {
    const BALANCE: &str = "ui-options-show-balance";
    for locale in ["en", "en-AU", "fr", "ja"] {
        select(locale, None);
        let linden = text(BALANCE);
        assert!(linden.contains("L$"), "{locale}: {linden}");
        assert_eq!(key_of(linden), Some(BALANCE), "{locale}");
        for symbol in ["KC", "OS$"] {
            let before = changes();
            set_currency(symbol);
            assert!(changes() > before, "{locale}: {symbol} counts as a change");
            let own = text(BALANCE);
            assert!(own.contains(symbol) && !own.contains("L$"), "{locale}: {own}");
            assert_eq!(key_of(own), Some(BALANCE), "{locale}: {own}");
            assert_eq!(key_of(text("common-apply")), Some("common-apply"), "{locale}: without L$");
            let copy = own.to_owned();
            assert_eq!(key_of(&copy), None, "{locale}: not the catalog's text");
        }
        set_currency("");
        assert_eq!(currency(), "L$");
        assert_eq!(key_of(text(BALANCE)), Some(BALANCE), "{locale}: L$ again");
    }
    select("default", None);
}
