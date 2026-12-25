// Copyright (C) 2026 novamcdowell (McDowells) and the Aurora Viewer
// contributors, GPL-3.0-or-later: an extension of the one place search
// ported from MCD Next (MCDSLCore/src/fuzzy_match.cpp), at the author's
// request (2026-12-03).
// See NOTICE.md.

//! What a place search means, not only what it says: "japanische Stadt mit
//! vielen Geschäften" looks for Japanese, urban places with shops. A small
//! local dictionary (English, German, French, Japanese; nothing leaves the
//! viewer) turns the words of a theme, a setting or an activity into the
//! words the Destination Guide's places and categories use, and drops the
//! little words of a sentence ("with", "many", "mit", "vielen", "avec"…).
//! Each word keeps its alternatives: a place matches the word when it
//! matches any of them (`fuzzy::Query::alts`).

/// A theme: the words that name it, and the words places use for it.
struct Theme {
    names: &'static [&'static str],
    means: &'static [&'static str],
}

const THEMES: &[Theme] = &[
    Theme {
        names: &[
            "japan",
            "japanese",
            "japanisch",
            "japanische",
            "japanischer",
            "japon",
            "japonais",
            "japonaise",
            "日本",
            "nihon",
            "tokyo",
            "kyoto",
        ],
        means: &["japan", "japanese", "asian", "anime", "international", "tokyo", "kyoto"],
    },
    Theme {
        names: &["anime", "manga", "アニメ"],
        means: &["anime", "manga", "japanese"],
    },
    Theme {
        names: &[
            "city",
            "town",
            "urban",
            "stadt",
            "großstadt",
            "grossstadt",
            "städtisch",
            "ville",
            "urbain",
            "都市",
            "街",
        ],
        means: &["urban", "city", "town", "downtown", "street", "noir"],
    },
    Theme {
        names: &[
            "shop",
            "shops",
            "shopping",
            "store",
            "stores",
            "mall",
            "geschäft",
            "geschäfte",
            "geschäften",
            "geschaeft",
            "geschaefte",
            "laden",
            "läden",
            "einkaufen",
            "boutique",
            "boutiques",
            "magasin",
            "magasins",
            "achats",
            "ショップ",
            "買い物",
        ],
        means: &["shopping", "shop", "store", "mall", "fashion", "market", "boutique"],
    },
    Theme {
        names: &["beach", "beaches", "strand", "strände", "plage", "plages", "ビーチ", "海"],
        means: &["beach", "beaches", "ocean", "sea", "island", "surf", "tropical"],
    },
    Theme {
        names: &["forest", "woods", "wald", "wälder", "forêt", "foret", "森", "nature", "natur"],
        means: &["forest", "woods", "nature", "parks", "garden", "trees"],
    },
    Theme {
        names: &["garden", "gardens", "garten", "gärten", "park", "jardin", "jardins", "庭", "庭園"],
        means: &["garden", "gardens", "park", "parks", "nature", "zen"],
    },
    Theme {
        names: &[
            "quiet",
            "calm",
            "peaceful",
            "relax",
            "ruhig",
            "ruhige",
            "ruhiger",
            "ruhigen",
            "entspannt",
            "calme",
            "paisible",
            "静か",
        ],
        means: &["calm", "quiet", "peaceful", "relax", "relaxing", "zen", "sit"],
    },
    Theme {
        names: &[
            "medieval",
            "mittelalter",
            "mittelalterlich",
            "médiéval",
            "medieval",
            "中世",
            "castle",
            "burg",
            "schloss",
            "château",
            "chateau",
        ],
        means: &["medieval", "castle", "castles", "ruins", "kingdom", "historical", "fantasy"],
    },
    Theme {
        names: &[
            "cyberpunk",
            "sci-fi",
            "scifi",
            "futuristic",
            "futuristisch",
            "science-fiction",
            "サイバーパンク",
            "neon",
        ],
        means: &["cyberpunk", "sci", "fi", "futuristic", "neon", "urban", "noir"],
    },
    Theme {
        names: &[
            "hogwarts", "magic", "magie", "zauber", "zauberei", "wizard", "witch", "hexe", "sorcier", "魔法", "fantasy", "fantasie",
        ],
        means: &["magic", "wizard", "fantasy", "school", "roleplay", "adventure", "castle"],
    },
    Theme {
        names: &["roleplay", "role-play", "rp", "rollenspiel", "jeu de rôle", "ロールプレイ"],
        means: &["roleplay", "role", "playing", "communities", "rp"],
    },
    Theme {
        names: &[
            "dating",
            "romance",
            "romantic",
            "romantisch",
            "liebe",
            "love",
            "rencontre",
            "amour",
            "恋愛",
            "デート",
        ],
        means: &["romance", "romantic", "dating", "love", "couples"],
    },
    Theme {
        names: &[
            "photo",
            "photos",
            "photography",
            "fotografie",
            "foto",
            "fotos",
            "photographie",
            "写真",
        ],
        means: &["photogenic", "photo", "photography", "spots", "scenic"],
    },
    Theme {
        names: &[
            "club",
            "clubs",
            "party",
            "dance",
            "disco",
            "tanzen",
            "tanz",
            "musik",
            "music",
            "musique",
            "soirée",
            "ダンス",
            "音楽",
        ],
        means: &["club", "clubs", "music", "dance", "dj", "live"],
    },
    Theme {
        names: &["game", "games", "spiel", "spiele", "jeu", "jeux", "ゲーム"],
        means: &["games", "game", "gaming", "rides", "arcade"],
    },
    Theme {
        names: &[
            "newcomer",
            "beginner",
            "neuling",
            "anfänger",
            "neu",
            "débutant",
            "nouveau",
            "初心者",
        ],
        means: &["newcomer", "friendly", "help", "welcome", "orientation", "tutorial"],
    },
    Theme {
        names: &["art", "kunst", "galerie", "gallery", "museum", "musée", "アート"],
        means: &["art", "gallery", "galleries", "museum", "museums", "exhibit"],
    },
    Theme {
        names: &["sailing", "segeln", "boot", "boat", "voile", "bateau"],
        means: &["sailing", "boating", "boat", "harbour", "harbor", "marina"],
    },
    Theme {
        names: &["horror", "haunted", "spuk", "gruselig", "hanté", "ホラー"],
        means: &["haunted", "horror", "spooky", "strange", "mysterious", "supernatural"],
    },
];

/// The little words of a sentence, in the dictionary's languages.
const STOP: &[&str] = &[
    "a", "an", "the", "with", "and", "or", "of", "in", "at", "for", "many", "lots", "some", "where", "i", "can", "to", "place", "places",
    "ein", "eine", "einen", "der", "die", "das", "den", "dem", "mit", "und", "oder", "von", "im", "in", "am", "für", "viel", "viele",
    "vielen", "wo", "ort", "orte", "un", "une", "le", "la", "les", "des", "du", "de", "avec", "et", "ou", "beaucoup", "lieu", "lieux",
    "の", "が", "で",
];

/// Adds the words a theme stands for, each once.
fn add_means(out: &mut Vec<String>, theme: &Theme) {
    for m in theme.means {
        let m = crate::place_search::fuzzy::fold(m);
        if !out.contains(&m) {
            out.push(m);
        }
    }
}

/// A word of a search and the words it stands for (itself first).
pub fn alternatives(folded: &str) -> Vec<String> {
    let mut out = vec![folded.to_owned()];
    for theme in THEMES {
        if theme.names.iter().any(|n| crate::place_search::fuzzy::fold(n) == folded) {
            add_means(&mut out, theme);
        }
    }
    out
}

/// A theme named in several words at the start of `words` ("sci-fi", "jeu de
/// rôle"): how many they are, and the words it stands for, its name written
/// as one word first (which finds the words apart too, `match_word`).
pub fn phrase(words: &[String]) -> Option<(usize, Vec<String>)> {
    THEMES.iter().find_map(|theme| {
        let mut names = theme.names.iter().filter(|n| n.contains([' ', '-']));
        names.find_map(|name| {
            let name = crate::place_search::fuzzy::words(name);
            words.starts_with(&name).then(|| {
                let mut out = vec![name.concat()];
                add_means(&mut out, theme);
                (name.len(), out)
            })
        })
    })
}

/// Whether a folded word is a little word of a sentence (dropped when the
/// search has other words).
pub fn is_stop(folded: &str) -> bool {
    STOP.iter().any(|s| crate::place_search::fuzzy::fold(s) == folded)
}

/// Whether the search reads as a sentence or names a theme: then it is
/// read with the dictionary.
pub fn applies(words: &[String]) -> bool {
    words.iter().any(|w| is_stop(w) || alternatives(w).len() > 1) || (0..words.len()).any(|i| phrase(&words[i..]).is_some())
}

#[cfg(test)]
mod tests {
    use crate::place_search::fuzzy::{Field, Query, Text, match_fields};

    #[test]
    fn a_sentence_becomes_its_themes() {
        let q = Query::smart("Japanische Stadt mit vielen Geschäften");
        assert_eq!(q.words, vec!["japanische", "stadt", "geschaften"]);
        assert!(q.alts[0].contains(&"japanese".to_owned()));
        assert!(q.alts[1].contains(&"urban".to_owned()));
        assert!(q.alts[2].contains(&"shopping".to_owned()), "{:?}", q.alts[2]);
        // the whole text is kept: only it is a name to the letter
        assert_eq!(q.folded, "japanische stadt mit vielen geschaften");
        // a plain name is read as it is, and so are little words alone
        let plain = Query::smart("Lantern Isle");
        assert!(plain.alts.iter().all(|a| a.len() == 1));
        assert_eq!(Query::smart("Des").words, vec!["des"]);
    }

    /// The names in several words mean what their short forms do.
    #[test]
    fn a_theme_named_in_several_words_is_one() {
        let same = |a: &str, b: &str| {
            let (a, b) = (Query::smart(a), Query::smart(b));
            assert_eq!(a.words.len(), b.words.len(), "{a:?} {b:?}");
            for (a, b) in a.alts.iter().zip(&b.alts) {
                assert_eq!(a[1..].iter().filter(|w| !b.contains(w)).count(), 0, "{a:?} {b:?}");
                assert!(a.len() > 1);
            }
        };
        same("sci-fi", "scifi");
        same("Science Fiction", "scifi");
        same("ruhige sci-fi Stadt", "ruhige scifi Stadt");
        same("role-play", "roleplay");
        same("jeu de rôle", "rp");
        // both forms find the theme, and the name written either way
        let (night, club, lab) = (Text::new("Neon Harbour"), Text::new("Old Sci-Fi Lab"), Text::new("SciFi Lab"));
        let cats = Text::new("Cyberpunk");
        for q in ["sci-fi", "scifi", "sci fi"] {
            let q = Query::smart(q);
            assert!(match_fields(&q, &[Field::new(&night, 100, true), Field::new(&cats, 60, true)]).full);
            assert!(match_fields(&q, &[Field::new(&club, 100, true)]).full);
            assert!(match_fields(&q, &[Field::new(&lab, 100, true)]).full);
        }
        // "jeu" alone is the theme of games
        assert!(Query::smart("jeu").alts[0].contains(&"arcade".to_owned()));
    }

    #[test]
    fn a_quiet_japanese_garden_is_found_in_any_language() {
        let name = Text::new("Saiko Gardens");
        let cats = Text::new("Nature Editors' Picks Anime International");
        let text = Text::new("Zen gardens, waterfalls and a tea house. A calm place to sit down.");
        let at = |q: &str| {
            match_fields(
                &Query::smart(q),
                &[
                    Field::new(&name, 100, true),
                    Field::new(&cats, 60, true),
                    Field::new(&text, 20, false),
                ],
            )
        };
        assert!(at("ruhiger japanischer Garten").full);
        assert!(at("quiet japanese garden").full);
        assert!(at("jardin japonais calme").full);
    }

    #[test]
    fn themes_find_places_by_their_categories() {
        let name = Text::new("Sakura Shopping District");
        let cats = Text::new("International Urban Shopping");
        let at = |q: &str| match_fields(&Query::smart(q), &[Field::new(&name, 100, true), Field::new(&cats, 60, true)]);
        assert!(at("japanische Stadt mit vielen Geschäften").found(), "German");
        assert!(at("japanese city with many shops").full, "English");
        assert!(at("ville japonaise avec des boutiques").found(), "French");
        let beach = Text::new("Surfcrest Beach Club");
        assert!(match_fields(&Query::smart("Strand"), &[Field::new(&beach, 100, true)]).full);
        let castle = Text::new("Amber Kingdom");
        let castle_cats = Text::new("Roleplay Castles Ruins");
        assert!(
            match_fields(
                &Query::smart("Mittelalter"),
                &[Field::new(&castle, 100, true), Field::new(&castle_cats, 60, true)]
            )
            .full
        );
        assert!(
            match_fields(
                &Query::smart("Hogwarts"),
                &[Field::new(&castle, 100, true), Field::new(&castle_cats, 60, true)]
            )
            .full
        );
    }
}
