// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] llui/llurlentry.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// December 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! The text given to a link, `[https://example.org Text]`.
//!
//! An ordinary text ("primfeed", "our Discord") is shown as written, with the
//! mark of its site, and the address on hover. A text that is a site's name is
//! shown as written on that site's own address; on another site's, it is
//! followed by the site the link leads to, gets the amber mark and asks before
//! it opens (`other_site`).
//!
//! The Second Life viewer, Firestorm and Alchemy show the address instead of a
//! text that has ".com" or "www." in it, or that is a link itself
//! (LLUrlEntryBase::isWikiLinkCorrect, indra/llui/llurlentry.cpp, the same rule
//! in the three). Aurora does so for a link; for a name it keeps the text and
//! adds the site, and knows every ending of a site's name, not ".com" alone.

use std::borrow::Cow;

/// What the conversation shows for a link to `url` written with `label`: the
/// label as written, its spaces included. One that names another site is
/// followed by the link's own, in the order a line draws it and without the
/// direction marks, so that the site comes after it.
pub(super) fn shown<'a>(label: Cow<'a, str>, url: &str) -> Cow<'a, str> {
    let named = crate::link_preview::host(&super::web_target(url)).zip(drawn_with_site(&label, url));
    let Some((site, (drawn, _))) = named else {
        return label;
    };
    let drawn: String = drawn.chars().filter(|c| !is_direction_mark(*c)).collect();
    format!("{} ({site})", crate::world::dialog_names::shown(&drawn)).into()
}

/// The site `text` names, when the link leads to another: a word with the
/// ending of a site's name (`tlds.txt`) that is neither the link's site, nor
/// above or below it, nor another name of it. `text` is what the link shows.
pub(super) fn other_site(text: &str, url: &str) -> Option<String> {
    drawn_with_site(text, url).map(|(_, named)| named)
}

/// `text` in the order a line draws it, and the other site it names.
fn drawn_with_site<'a>(text: &'a str, url: &str) -> Option<(Cow<'a, str>, String)> {
    let real = crate::link_preview::host(&super::web_target(url))?;
    as_drawn(text).into_iter().find_map(|text| {
        let plain = plain(&text);
        // read a second time with its ASCII characters alone
        let ascii: String = plain.chars().filter(char::is_ascii).collect();
        let named = [plain, ascii].iter().find_map(|reading| site_in(reading, &real, url))?;
        Some((text, named))
    })
}

/// The direction marks of a line without any right-to-left letter.
fn is_direction_mark(c: char) -> bool {
    matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// The first word of `plain` that names a site other than `real`.
fn site_in(plain: &str, real: &str, url: &str) -> Option<String> {
    plain
        .split(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | '.')))
        .flat_map(|word| word.split(".."))
        .map(|word| word.trim_matches(['.', '-']))
        .map(|word| word.strip_prefix("www.").unwrap_or(word))
        .flat_map(|word| [word, before_a_hyphen(word)])
        .find(|word| {
            word.rsplit_once('.').is_some_and(|(_, ending)| ENDINGS.contains(ending))
                && !same_site(word, real)
                && !names_the_file(word, url)
        })
        .map(str::to_owned)
}

/// "example.org-news": the site, without what a hyphen ties to its ending.
fn before_a_hyphen(word: &str) -> &str {
    let dot = word.find('.').unwrap_or(word.len());
    word[dot..].find('-').map_or(word, |hyphen| &word[..dot + hyphen])
}

/// `text` in the orders a line may draw it in: as written, and, when it holds
/// right-to-left letters or marks, as a line read from the left and one read
/// from the right lay it out (`ui/bidi.rs`).
fn as_drawn(text: &str) -> Vec<Cow<'_, str>> {
    let mut drawn = vec![Cow::Borrowed(text)];
    if text.contains(is_direction_mark) || crate::ui::bidi::has_rtl(text) {
        for level in [unicode_bidi::Level::ltr(), unicode_bidi::Level::rtl()] {
            let info = unicode_bidi::BidiInfo::new(text, Some(level));
            let lines = info.paragraphs.iter().map(|p| info.reorder_line(p, p.range.clone()));
            drawn.push(Cow::Owned(lines.collect()));
        }
    }
    drawn
}

/// Every top-level domain.
static ENDINGS: std::sync::LazyLock<std::collections::HashSet<&str>> = std::sync::LazyLock::new(|| {
    include_str!("tlds.txt")
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect()
});

/// Sites with two names: the short one a "Share" button gives, and the one
/// people know.
const TWO_NAMES: &[(&str, &str)] = &[
    ("secondlife.com", "second.life"),
    ("youtube.com", "youtu.be"),
    ("discord.com", "discord.gg"),
    ("flickr.com", "flic.kr"),
    ("reddit.com", "redd.it"),
    ("twitter.com", "x.com"),
];

fn same_site(named: &str, real: &str) -> bool {
    let within = |a: &str, b: &str| a == b || a.strip_suffix(b).is_some_and(|sub| sub.ends_with('.'));
    within(named, real)
        || within(real, named)
        || TWO_NAMES
            .iter()
            .any(|(a, b)| (within(named, a) && within(real, b)) || (within(named, b) && within(real, a)))
}

/// "readme.md" on the address of that file, whatever its query or its anchor:
/// some file endings are also those of countries. A name with one dot alone: a
/// longer one could hold a site's name.
fn names_the_file(word: &str, url: &str) -> bool {
    const FILES: &[&str] = &["md", "mov", "pl", "ps", "py", "rs", "sh", "zip"];
    word.split_once('.').is_some_and(|(_, ending)| FILES.contains(&ending))
        && reqwest::Url::parse(&super::web_target(url)).is_ok_and(|url| {
            let path = crate::slapp::unescape(url.path()).to_lowercase();
            path.rsplit('/').next().is_some_and(|last| last == word)
        })
}

/// `text` normalised to compare it with an address: in lower case, without the
/// characters that draw nothing nor the spaces before a dot, the variants of
/// its letters and signs folded (`folded`), as isWikiLinkCorrect does for four
/// dots, four colons, a slash and an h.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().filter(|c| !draws_nothing(*c)) {
        let c = match c {
            // full-width forms, one by one those of ASCII
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            c => c,
        };
        for c in c.to_lowercase().map(folded) {
            if c == '.' {
                out.truncate(out.trim_end().len());
            }
            out.push(c);
        }
    }
    out
}

fn draws_nothing(c: char) -> bool {
    matches!(
        c,
        '\u{AD}' | '\u{300}'..='\u{36F}' | '\u{61C}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}' | '\u{180B}'..='\u{180F}'
            | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{2800}' | '\u{3164}'
            | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}' | '\u{FFA0}' | '\u{1D173}'..='\u{1D17A}' | '\u{E0000}'..='\u{E0FFF}'
    )
}

/// The sign or the Latin letter that `c`, in lower case, is folded to: the
/// common variants, the site shown after the text covers the others.
fn folded(c: char) -> char {
    match c {
        '\u{2024}' | '\u{FE52}' | '\u{5C5}' | '\u{3002}' | '\u{FF61}' | '\u{6D4}' | '\u{B7}' => '.',
        // the other small dots the viewer's fonts draw, on the line or above it
        '\u{387}' | '\u{2027}' | '\u{2219}' | '\u{22C5}' | '\u{2E31}' | '\u{2E33}' | '\u{2E3C}' | '\u{A78F}' | '\u{A4F8}' => '.',
        '\u{701}' | '\u{702}' | '\u{660}' | '\u{6F0}' | '\u{30FB}' | '\u{FF65}' | '\u{1427}' => '.',
        // Cyrillic, Greek and the small Roman numerals
        '\u{430}' | '\u{3B1}' => 'a',
        '\u{441}' | '\u{3F2}' | '\u{217D}' => 'c',
        '\u{501}' | '\u{217E}' => 'd',
        '\u{435}' => 'e',
        '\u{261}' => 'g',
        '\u{4BB}' => 'h',
        '\u{456}' | '\u{3B9}' | '\u{2170}' => 'i',
        '\u{4CF}' | '\u{217C}' => 'l',
        '\u{43C}' | '\u{217F}' => 'm',
        '\u{43E}' | '\u{3BF}' => 'o',
        '\u{440}' | '\u{3C1}' => 'p',
        '\u{455}' => 's',
        '\u{442}' | '\u{3C4}' => 't',
        '\u{3BD}' | '\u{475}' | '\u{2174}' => 'v',
        '\u{51D}' => 'w',
        '\u{445}' | '\u{3C7}' | '\u{2179}' => 'x',
        '\u{443}' | '\u{3B3}' => 'y',
        c => c,
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Seg, segments};
    use super::*;

    /// What the conversation shows for `address` given `label`.
    fn seen(address: &str, label: &str) -> String {
        let text = format!("[{address} {label}]");
        match segments(&text).as_slice() {
            [Seg::Url(address) | Seg::App(address, _)] => (*address).to_owned(),
            [Seg::Labelled(label, _)] => label.to_string(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_text_is_shown_as_written_unless_it_names_another_site() {
        const INVITE: &str = "https://discord.gg/abcdefgh";
        for label in [
            "primfeed",
            "our Discord",
            "Our  shop...  is open",
            "\u{2726} P R I M F E E D \u{2726}",
            "discord.gg",
        ] {
            assert_eq!(seen(INVITE, label), label, "{label:?}");
        }
        for (label, expected) in [
            ("example.com/news", "example.com/news (discord.gg)"),
            ("example  .com/news", "example  .com/news (discord.gg)"),
            ("ko-fi.com/someone", "ko-fi.com/someone (discord.gg)"),
            // with direction marks: in the order of the line
            ("\u{202E}swen/moc.elpmaxe", "example.com/news (discord.gg)"),
            ("\u{200F}om/news\u{200F}example.c\u{200F}", "example.com/news (discord.gg)"),
            // a link in the text: the address alone
            ("https://example.com/news", INVITE),
            ("www.example.com", INVITE),
        ] {
            assert_eq!(seen(INVITE, label), expected, "{label:?}");
        }
        // a script's page
        let script = "http://simhost-0123456789abcdef0.agni.secondlife.io:12046/cap/x";
        assert_eq!(
            seen(script, "example.com/news"),
            "example.com/news (simhost-0123456789abcdef0.agni.secondlife.io)"
        );
        assert_eq!(seen(script, "My region's page"), "My region's page");
        // a command keeps its text
        assert_eq!(seen("secondlife:///app/chat/7/yes", "Yes"), "Yes");
    }

    #[test]
    fn a_text_that_names_another_site_is_read_whatever_its_ending() {
        const INVITE: &str = "https://discord.gg/abcdefgh";
        for (label, named) in [
            ("example.com/news", "example.com"),
            ("example.io/help", "example.io"),
            ("shop.example.co.uk", "shop.example.co.uk"),
            ("ko-fi.com/someone", "ko-fi.com"),
            ("example.support/hours", "example.support"),
            ("http://bbc.co.uk/news", "bbc.co.uk"),
            ("Example.COM", "example.com"),
            ("The news of example.com, today", "example.com"),
            ("example .com/news", "example.com"),
            // with the site the viewer writes after it
            ("example.com/news (discord.gg)", "example.com"),
            // a hyphen after the ending
            ("example.com-news", "example.com"),
            ("my-example.com-news/help", "my-example.com"),
            // normalised (`plain`)
            ("example\u{200A}.com", "example.com"),
            ("example\u{200B}.com", "example.com"),
            ("example.c\u{3164}om", "example.com"),
            ("example\u{FF0E}com", "example.com"),
            ("example.\u{441}\u{43E}m", "example.com"),
            ("example\u{2027}com/news", "example.com"),
            ("example\u{2E3C}com", "example.com"),
            // read with its ASCII characters alone
            ("example.c\u{FFF0}om/news", "example.com"),
            ("example.c\u{5B0}om", "example.com"),
            ("example.c\u{20DD}om", "example.com"),
            // with direction marks (`as_drawn`)
            ("\u{202E}swen/moc.elpmaxe", "example.com"),
            ("\u{2067}\u{202E}swen/moc.elpmaxe", "example.com"),
            ("\u{200F}om/news\u{200F}example.c\u{200F} (discord.gg)", "example.com"),
        ] {
            assert_eq!(other_site(label, INVITE).as_deref(), Some(named), "{label:?}");
            // the mark and the question read what is shown: the same site
            let seen = seen(INVITE, label);
            assert!(
                seen == INVITE || other_site(&seen, INVITE).is_some(),
                "{label:?} is shown as {seen:?}"
            );
        }
    }

    #[test]
    fn a_file_is_named_by_the_path_of_its_address() {
        for url in [
            "https://example.org/a?file=/example.sh",
            "https://example.org/a#/example.sh",
            "https://example.org/",
        ] {
            assert_eq!(other_site("example.sh", url).as_deref(), Some("example.sh"), "{url}");
        }
        assert_eq!(other_site("example.sh", "https://example.org/a/example.sh"), None);
    }

    #[test]
    fn a_text_of_the_links_own_site_is_left_alone() {
        for (label, url) in [
            ("primfeed", "https://www.primfeed.com/someone"),
            ("our Discord (discord.gg)", "https://discord.gg/abcdefgh"),
            ("discord.gg/official", "https://discord.gg/official"),
            ("discord.com", "https://discord.gg/abcdefgh"),
            ("youtube.com/watch", "https://youtu.be/abc"),
            ("secondlife.com", "https://marketplace.secondlife.com/p/a/1"),
            ("marketplace.secondlife.com", "https://secondlife.com/shop"),
            ("www.example.org/a", "http://example.org/a"),
            ("readme.md", "https://github.com/someone/project/blob/main/README.md"),
            ("README.md", "https://github.com/someone/project/blob/main/README.md#usage"),
            ("README.md", "https://github.com/someone/project/blob/main/README.md?plain=1"),
            ("Version 1.2.3", "https://github.com/x"),
            ("v2.0 notes.txt", "https://github.com/x"),
            ("Mr. Smith's gallery", "https://flickr.com/x"),
            ("Mr.Smith", "https://flickr.com/x"),
            ("50% off, today only.", "https://example.org"),
            ("Our shop... is open", "https://example.org"),
            ("~*.:Nomad:.*~", "https://example.org"),
            ("Node.js guide", "https://nodejs.org"),
            ("ko-fi.com/someone", "https://ko-fi.com/someone"),
            ("my-shop.example.org-news", "https://my-shop.example.org/news"),
            ("\u{645}\u{62A}\u{62C}\u{631}\u{646}\u{627} (example.org)", "https://example.org"),
            ("Cr\u{E8}me br\u{FB}l\u{E9}e", "https://example.org"),
        ] {
            assert_eq!(other_site(label, url), None, "{label:?}");
        }
    }
}
