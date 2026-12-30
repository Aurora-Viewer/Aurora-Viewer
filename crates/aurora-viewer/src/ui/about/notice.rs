//! The Licences tab reads NOTICE.md, built into the viewer, so that the
//! window and the repository never disagree (the Legacy Viewer's licenses
//! tab reads its licenses.txt the same way). Only what that file uses is
//! read: `##` headings, paragraphs, `-` and `*` items and tables, whose header and
//! rule rows are left out; links keep their text, bold and code marks go.

/// NOTICE.md at the repository root.
const NOTICE: &str = include_str!("../../../../../NOTICE.md");

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Heading(String),
    Paragraph(String),
    Item(String),
    /// A table row: its first cell names the work, its last one the licence.
    Row {
        work: String,
        licence: String,
    },
}

/// NOTICE.md, read once.
pub fn blocks() -> &'static [Block] {
    static BLOCKS: std::sync::OnceLock<Vec<Block>> = std::sync::OnceLock::new();
    BLOCKS.get_or_init(|| parse(NOTICE))
}

pub fn parse(text: &str) -> Vec<Block> {
    let mut out = Vec::new();
    // the lines of the paragraph or item being read (true for an item):
    // an item's indented lines continue it
    let mut pending: Option<(bool, Vec<&str>)> = None;
    // a table's first row is its header
    let mut in_table = false;
    let flush = |pending: &mut Option<(bool, Vec<&str>)>, out: &mut Vec<Block>| {
        if let Some((item, lines)) = pending.take() {
            let text = inline(&lines.join(" "));
            out.push(if item { Block::Item(text) } else { Block::Paragraph(text) });
        }
    };
    for line in text.lines() {
        let line = line.trim();
        if let Some(cells) = line.strip_prefix('|') {
            flush(&mut pending, &mut out);
            let cells: Vec<&str> = cells.trim_end_matches('|').split('|').map(str::trim).collect();
            let rule = cells.iter().all(|c| !c.is_empty() && c.chars().all(|ch| matches!(ch, '-' | ':')));
            if !in_table {
                in_table = true;
            } else if !rule && let (Some(first), Some(last)) = (cells.first(), cells.last()) {
                out.push(Block::Row {
                    work: inline(first),
                    licence: inline(last),
                });
            }
            continue;
        }
        in_table = false;
        if line.is_empty() || line.starts_with("# ") {
            // a blank line ends a block; the file's own title is left out
            // (the tab has its own)
            flush(&mut pending, &mut out);
        } else if let Some(heading) = line.strip_prefix("## ") {
            flush(&mut pending, &mut out);
            out.push(Block::Heading(inline(heading)));
        } else if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            flush(&mut pending, &mut out);
            pending = Some((true, vec![item]));
        } else {
            pending.get_or_insert_with(|| (false, Vec::new())).1.push(line);
        }
    }
    flush(&mut pending, &mut out);
    out
}

/// Plain text of a Markdown line: `[text](url)` gives its text, `<url>`
/// its url; bold marks and backticks go (a lone `*` stays: `vcruntime140*.dll`).
fn inline(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c == '['
            && let Some(close) = rest.find("](")
            && let Some(end) = rest[close..].find(')')
        {
            out.push_str(&rest[1..close]);
            rest = &rest[close + end + 1..];
            continue;
        }
        if c == '<'
            && let Some(end) = rest.find('>')
            && rest[1..end].starts_with("http")
        {
            out.push_str(&rest[1..end]);
            rest = &rest[end + 1..];
            continue;
        }
        if let Some(after) = rest.strip_prefix("**") {
            rest = after;
            continue;
        }
        if c != '`' {
            out.push(c);
        }
        rest = &rest[c.len_utf8()..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::about::credits::{AUTHORS, OTHER_NAMES};

    #[test]
    fn reads_headings_paragraphs_items_and_table_rows() {
        let text = "# Notices\n\nFree **software**, see [LICENSE](LICENSE).\nSecond line.\n\n## Assets\n\n| Asset | Location | License |\n|---|---|---|\n| Icons — `a` | `x/` | MIT ([LICENSE](y)) |\n| `vc*.dll` | | MIT |\n\n- Viewer — <https://example.org>\n* Redistributions must\n  retain the notice.\n";
        assert_eq!(
            parse(text),
            vec![
                Block::Paragraph("Free software, see LICENSE. Second line.".into()),
                Block::Heading("Assets".into()),
                Block::Row {
                    work: "Icons — a".into(),
                    licence: "MIT (LICENSE)".into()
                },
                Block::Row {
                    work: "vc*.dll".into(),
                    licence: "MIT".into()
                },
                Block::Item("Viewer — https://example.org".into()),
                Block::Item("Redistributions must retain the notice.".into()),
            ]
        );
    }

    #[test]
    fn the_built_in_notice_names_the_copyright_the_licence_and_every_bundled_work() {
        let blocks = blocks();
        // the copyright line opens the Licences tab: modified versions must
        // keep it on screen (GPLv3 section 5(d))
        assert!(matches!(&blocks[0], Block::Paragraph(p) if p.starts_with("Copyright © ") && p.contains("Aurora Viewer contributors")));
        assert!(matches!(&blocks[1], Block::Paragraph(p) if p.contains("GNU General Public License")));
        let rows = blocks.iter().filter(|b| matches!(b, Block::Row { .. })).count();
        let table_lines = NOTICE.lines().filter(|l| l.trim_start().starts_with('|')).count();
        let tables = NOTICE.lines().filter(|l| l.trim_start().starts_with("|---")).count();
        // each table loses its header and its rule
        assert_eq!(rows, table_lines - 2 * tables);
        assert!(blocks.iter().all(|b| match b {
            Block::Heading(t) | Block::Paragraph(t) | Block::Item(t) => !t.contains("](") && !t.contains("**"),
            Block::Row { work, licence } => !work.is_empty() && !licence.is_empty() && !licence.contains("]("),
        }));
    }

    /// A ported file renamed or moved must keep its authors' credit: every
    /// path of the "Authors of the ported code" table still exists. A path
    /// starting with a crate (`aurora-viewer/src/…`) sets the folder of the
    /// short ones after it, up to the next `;`.
    #[test]
    fn the_ported_code_credits_name_files_that_exist() {
        let crates = crate::test_paths::package_dir().join("..");
        // the table of the checkout whose files are looked for, not the one built in
        let notice = std::fs::read_to_string(crates.join("../NOTICE.md")).expect("NOTICE.md at the repository root");
        let table = notice
            .split("## Authors of the ported code")
            .nth(1)
            .and_then(|s| s.split("\n## ").next())
            .expect("NOTICE.md credits the authors of the ported code");
        let mut checked = 0;
        let mut missing = Vec::new();
        for row in table.lines().filter(|l| l.starts_with("| ") && !l.starts_with("| Original")) {
            let ported = row.split('|').nth(2).unwrap_or_default();
            for group in ported.split(';') {
                let mut base = String::new();
                for path in group.split('`').skip(1).step_by(2) {
                    let full = if path.starts_with("aurora-") {
                        base = path.split_once("/src/").map(|(c, _)| format!("{c}/src/")).unwrap_or_default();
                        path.to_owned()
                    } else {
                        format!("{base}{path}")
                    };
                    checked += 1;
                    if !crates.join(&full).exists() {
                        missing.push(full);
                    }
                }
            }
        }
        assert!(checked > 50, "the table's paths were not read");
        assert!(missing.is_empty(), "NOTICE.md credits files that no longer exist: {missing:?}");
    }

    /// A file that names a source of the Second Life viewer or of Firestorm
    /// carries that source's copyright notice itself (AGENTS.md, section 2):
    /// the credit travels with the code, not only in NOTICE.md.
    #[test]
    fn files_naming_a_ported_source_open_with_its_copyright_notice() {
        // split, so that this file does not match itself
        let signs = [concat!("ind", "ra/"), concat!("originally ", "LGPL")];
        let notice = concat!("// Original copyright ", "notices of the code");
        let mut folders = vec![crate::test_paths::package_dir().join("..")];
        let (mut checked, mut bare) = (0, Vec::new());
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).expect("the crates folder is readable") {
                let path = entry.expect("the crates folder is readable").path();
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                if !path.extension().is_some_and(|e| e == "rs" || e == "wgsl") {
                    continue;
                }
                let text = std::fs::read_to_string(&path).expect("a source file is UTF-8");
                let names_a_source = text
                    .lines()
                    .filter_map(|line| line.split_once("//").map(|(_, comment)| comment))
                    .any(|comment| signs.iter().any(|sign| comment.contains(sign)));
                if names_a_source {
                    checked += 1;
                    if !text.trim_start_matches('\u{feff}').starts_with(notice) {
                        bare.push(path);
                    }
                }
            }
        }
        assert!(checked > 500, "the ported files were not read");
        assert!(bare.is_empty(), "ported files without their copyright notice: {bare:#?}");
    }

    /// Second names in the notices, with the name [`AUTHORS`] shows.
    const SECOND_NAMES: &[(&str, &str)] = &[
        ("Greg Hendrickson", "LordGregGreg Back"),
        ("arminweatherwax", "Armin Weatherwax"),
        ("Radiance Viewer", "PyKat Resident"),
        ("Sebastien Lagarde", "Sébastien Lagarde"),
    ];

    /// Linden Lab and its staff, who need no row; the other viewers'
    /// projects are in [`OTHER_NAMES`].
    const LINDEN_LAB: &[&str] = &["Linden Research", "James Cook", "Richard Nelson", "Tom Yedwab"];

    /// Every word the notices' statements hold beside the names, in lower
    /// case: any other word is taken for a name no list has.
    const WORDS: &str = "copyright c portions with modifications all rights reserved inc the and by in second life me \
        too firestorm authors author contributors changes contributions a patch feature after imported wrote this file \
        these files originally lgpl only or later parts under mit licence license sources s bsd clause boost software \
        beer ware revision wtfpl version apache used here cc no individual notice stated line its header history viewer \
        repository aperture black dragon sl kb world minimapoverlay catznip parallax corrected cubemaps ray sphere \
        intersection";

    /// Where a text in lower case names someone, as whole words.
    fn places(text: &str, name: &str) -> Vec<std::ops::Range<usize>> {
        let part_of_a_word = |c: char| c.is_alphanumeric() || c == '_';
        let name = name.to_lowercase();
        let found = text.match_indices(&name).map(|(at, _)| at..at + name.len());
        found
            .filter(|at| !text[..at.start].ends_with(part_of_a_word) && !text[at.end..].starts_with(part_of_a_word))
            .collect()
    }

    /// The authors a text names, whatever the case.
    fn authors_in(text: &str) -> std::collections::BTreeSet<&'static str> {
        let text = text.to_lowercase();
        let authors = AUTHORS.iter().map(|name| (*name, *name));
        authors
            .chain(SECOND_NAMES.iter().copied())
            .filter(|(name, _)| !places(&text, name).is_empty())
            .map(|(_, shown)| shown)
            .collect()
    }

    /// A statement that lists contributors: what it says of their changes
    /// stands in parentheses.
    fn lists_changes(statement: &str) -> bool {
        let statement = statement.to_lowercase();
        statement.starts_with("with changes by") || statement.starts_with("with contributions by")
    }

    /// What is left of a statement without the names the lists have and
    /// [`WORDS`]: a name no list has, or a new word. The remarks on
    /// contributors' changes are free text and are not read.
    fn unknown_words(statement: &str) -> String {
        let mut text = statement.to_lowercase();
        if lists_changes(statement) {
            let mut depth = 0_i32;
            text.retain(|c| {
                depth += i32::from(c == '(');
                let outside = depth == 0;
                depth -= i32::from(c == ')');
                outside
            });
            if depth != 0 {
                return format!("parentheses that do not match in \"{statement}\"");
            }
        }
        let second = SECOND_NAMES.iter().map(|(name, _)| name);
        let mut names: Vec<_> = AUTHORS.iter().chain(second).chain(OTHER_NAMES).chain(LINDEN_LAB).collect();
        // the longest first: a name can hold another one
        names.sort_by_key(|name| std::cmp::Reverse(name.len()));
        for name in names {
            for at in places(&text, name).into_iter().rev() {
                text.replace_range(at, ",");
            }
        }
        let words = text.split(|c: char| !c.is_alphanumeric());
        let known = |word: &str| WORDS.split_whitespace().any(|w| w == word) || word.chars().all(|c| c.is_ascii_digit());
        words.filter(|word| !known(word)).collect::<Vec<_>>().join(" ")
    }

    /// The entries of a file's notices: the sources of each one, and its
    /// statements (copyright, licence, contributors), their lines joined.
    fn notice_entries(text: &str) -> Vec<(String, Vec<String>)> {
        let text = text.trim_start_matches('\u{feff}');
        if !text.starts_with(concat!("// Original copyright ", "notices of the code")) {
            return Vec::new();
        }
        let opens_a_statement = |line: &str| {
            let line = line.to_lowercase();
            let starts = [
                "copyright",
                "portions copyright",
                "(c) ",
                "©",
                "with changes by",
                "with contributions by",
                "originally",
                "no copyright",
                "all rights",
                "author:",
                "authors:",
                "mit",
                "wtfpl",
            ];
            starts.iter().any(|start| line.starts_with(start)) || ["licence", "license", "bsd"].iter().any(|word| line.contains(word))
        };
        let lists_files = |line: &str| {
            line.trim_end_matches(',')
                .split(", ")
                .all(|path| path.contains('/') && path.contains('.'))
        };
        let mut entries: Vec<(String, Vec<String>)> = Vec::new();
        let mut open = false;
        let block = text.lines().skip(1).map_while(|line| line.strip_prefix("//"));
        for line in block.take_while(|line| !line.starts_with(['!', '/'])) {
            let words = line.trim();
            // sources are indented by three spaces, statements by five; a
            // source's second line can stand with the statements
            let indent = line.len() - line.trim_start().len();
            if indent < 3 {
                open = false;
                continue;
            }
            match entries.last_mut().filter(|_| open) {
                Some((sources, statements)) if statements.is_empty() && (indent == 3 || lists_files(words)) => {
                    sources.push(' ');
                    sources.push_str(words);
                }
                Some((_, statements)) if indent > 3 => match statements.last_mut() {
                    Some(last) if !opens_a_statement(words) => {
                        last.push(' ');
                        last.push_str(words);
                    }
                    _ => statements.push(words.to_owned()),
                },
                _ if indent == 3 => {
                    entries.push((words.to_owned(), Vec::new()));
                    open = true;
                }
                // a statement that follows no source, after a blank line
                _ => {
                    entries.push((String::new(), vec![words.to_owned()]));
                    open = true;
                }
            }
        }
        entries
    }

    /// The files of each author's rows in the "Authors of the ported code"
    /// tables (paths read as in the test above).
    fn credited_files(notice: &str) -> std::collections::BTreeMap<&'static str, Vec<String>> {
        let mut credited = std::collections::BTreeMap::<_, Vec<String>>::new();
        let section = notice.split("## Authors of the ported code").nth(1).unwrap_or_default();
        let section = section.split("\n## ").next().unwrap_or_default();
        for row in section.lines().filter(|l| l.starts_with("| ") && !l.starts_with("| Original")) {
            let mut cells = row.split('|').skip(1);
            let authors = authors_in(cells.next().unwrap_or_default());
            for group in cells.next().unwrap_or_default().split(';') {
                let mut base = String::new();
                for path in group.split('`').skip(1).step_by(2) {
                    let full = if path.starts_with("aurora-") {
                        base = path.split_once("/src/").map(|(c, _)| format!("{c}/src/")).unwrap_or_default();
                        path.to_owned()
                    } else {
                        format!("{base}{path}")
                    };
                    for author in &authors {
                        credited.entry(*author).or_default().push(full.clone());
                    }
                }
            }
        }
        credited
    }

    /// What a file's notices owe NOTICE.md: how many authors they name, the
    /// ones none of whose rows has the file, and what no list knows.
    fn missing_credits(
        file: &str,
        text: &str,
        credited: &std::collections::BTreeMap<&'static str, Vec<String>>,
    ) -> (usize, Vec<String>, Vec<String>) {
        let mut sources_of = std::collections::BTreeMap::<&str, Vec<String>>::new();
        let mut unknown = Vec::new();
        for (sources, statements) in notice_entries(text) {
            // NOTICE.md credits RLVa's own files in a paragraph, for every
            // file that names them
            let names = sources.split(',').map(|s| s.rsplit(['/', ' ']).next().unwrap_or_default());
            let rlva = names.into_iter().all(|name| name.starts_with("rlv"));
            for statement in &statements {
                let words = unknown_words(statement);
                if !words.is_empty() {
                    unknown.push(format!("{file}: {words} ({sources})"));
                }
                for author in authors_in(statement) {
                    let of = sources_of.entry(author).or_default();
                    if !(rlva && author == "Kitty Barnett" && !lists_changes(statement)) {
                        of.push(sources.clone());
                    }
                }
            }
        }
        let has_a_row = |author: &str| {
            credited
                .get(author)
                .is_some_and(|files| files.iter().any(|f| f == file || (f.ends_with('/') && file.starts_with(f))))
        };
        let missing = sources_of
            .iter()
            .filter(|(author, sources)| !sources.is_empty() && !has_a_row(author))
            .map(|(author, sources)| format!("{file}: {author} ({})", sources.join("; ")))
            .collect();
        (sources_of.len(), missing, unknown)
    }

    #[test]
    fn a_missing_credit_names_the_file_and_the_author() {
        let notice = "## Authors of the ported code\n\n| Original code | Ported in | Licence |\n|---|---|---|\n\
            | Radar — Copyright © 2013 Ansariel Hiller | `aurora-viewer/src/world/radar.rs`, `ui/people/`; `aurora-net/src/caps.rs` | LGPL |\n\n\
            ## Next\n\n| Zi Ree | `aurora-viewer/src/app.rs` | LGPL |\n";
        let credited = credited_files(notice);
        let text = concat!(
            "// Original copyright ",
            "notices of the code this file ports or follows:\n\
             //   newview/fsradar.cpp,\n\
             //   newview/fsradar.h\n\
             //     Copyright (c) 2013 Ansariel Hiller @ Second Life\n\
             //     originally the sources' LICENSE\n\
             //     with changes by Liny Odell (FS:LO, one thing, another) and Some\n\
             //     Body (patch provided)\n\
             //   newview/rlvhandler.cpp, newview/rlvhandler.h\n\
             //     Copyright (c) 2009-2020, Kitty Barnett\n\
             //   newview/other.cpp\n\
             //     (C) 2011 Jane Doe\n\
             // See NOTICE.md.\n\
             //! Zi Ree is not in the notices.\n",
        );
        let owed = |file: &str| missing_credits(file, text, &credited);
        let (names, missing, unknown) = owed("aurora-viewer/src/ui/chat.rs");
        assert_eq!(names, 3);
        assert_eq!(
            missing,
            [
                "aurora-viewer/src/ui/chat.rs: Ansariel Hiller (newview/fsradar.cpp, newview/fsradar.h)",
                "aurora-viewer/src/ui/chat.rs: Liny Odell (newview/fsradar.cpp, newview/fsradar.h)",
            ]
        );
        assert_eq!(
            unknown,
            [
                "aurora-viewer/src/ui/chat.rs: some body (newview/fsradar.cpp, newview/fsradar.h)",
                "aurora-viewer/src/ui/chat.rs: jane doe (newview/other.cpp)"
            ]
        );
        // a row's file, its folder and its second crate
        for file in [
            "aurora-viewer/src/world/radar.rs",
            "aurora-viewer/src/ui/people/list.rs",
            "aurora-net/src/caps.rs",
        ] {
            assert!(owed(file).1.iter().all(|m| !m.contains("Ansariel")), "{file}");
        }
        assert!(owed("aurora-viewer/src/caps.rs").1.iter().any(|m| m.contains("Ansariel")));
    }

    #[test]
    fn a_name_no_list_has_is_seen_wherever_a_notice_puts_it() {
        let credited = std::collections::BTreeMap::new();
        let unknown = |lines: &str| {
            let text = format!(
                "// Original copyright {}\n//   newview/a.cpp,\n//     newview/a.h\n{lines}",
                "notices of the code:"
            );
            missing_credits("a.rs", &text, &credited).2
        };
        let linden = "//     Copyright (C) 2010, Linden Research, Inc.\n";
        for line in [
            "//     Copyright (C) 2012 Jane Doe",
            "//     copyright (c) 2012 jane doe @ Second Life",
            "//     With modifications Copyright (C) 2012 Jane Doe",
            "//     Portions Copyright (C) 2012, Zi Ree, Jane Doe",
            "//     Copyright (C) 2012\n//     Jane Doe",
            "//     Copyright (C) 2012 Zi Ree (Jane Doe)",
            "//     Authors: Jane Doe",
            "//     Author: James Cook, Jane Doe",
            "//     Jane Doe wrote this file",
            "//     by Jane Doe",
            "//     with contributions by Jane Doe (one thing)",
            "//     with changes by Zi Ree (FS:Zi, one thing) and Jane Doe\n//     (FS:JD, another)",
            "//     originally the sources' licence, Jane Doe",
            "//    Copyright (C) 2012 Jane Doe",
        ] {
            let seen = ["a.rs: jane doe (newview/a.cpp, newview/a.h)"];
            assert_eq!(unknown(&format!("{linden}{line}\n// See NOTICE.md.\n")), seen, "{line}");
            assert_eq!(unknown(&format!("{line}\n{linden}")), seen, "{line}");
        }
        assert_eq!(unknown("//     with changes by Zi Ree (one thing\n").len(), 1);
        // after a blank line, a statement has lost its source and is read
        assert_eq!(unknown(&format!("{linden}//\n//     (C) 2012 Jane Doe\n")), ["a.rs: jane doe ()"]);
        // names the lists have, whatever the case, and remarks
        for line in [
            "//     Authors: zi ree@firestorm, James Cook",
            "//     (c) 2012 The Phoenix Firestorm Project, Inc. All rights reserved",
            "//     with changes by Zi Ree (FS:Zi, a remark, after some words) after a patch by Trish",
        ] {
            assert!(unknown(&format!("{linden}{line}\n")).is_empty(), "{line}");
        }
    }

    /// Whoever the notices a file opens with name (its first lines, from
    /// "Original copyright notices of the code" on) has a row in NOTICE.md's
    /// "Authors of the ported code" with that file (AGENTS.md, section 2), and
    /// every name there is one the lists have. It compares the two texts, and
    /// cannot see:
    /// - a notice outside that block: one of another form, such as AMD's in
    ///   `fsr.rs` and `shaders/fsr/` (NOTICE.md, "Bundled assets"), or one
    ///   further down in the file;
    /// - a source or an author missing from both, or a file without notices;
    /// - which source a row is about: any row of the author that has the file,
    ///   or its folder, will do;
    /// - a name in the remark on a contributor's changes, on a source's line
    ///   or on one indented by less than four spaces, or made of [`WORDS`].
    #[test]
    fn everyone_a_files_notices_name_has_a_row_with_that_file() {
        let crates = crate::test_paths::package_dir().join("..");
        let notice = std::fs::read_to_string(crates.join("../NOTICE.md")).expect("NOTICE.md at the repository root");
        let credited = credited_files(&notice);
        let mut folders = vec![crates.clone()];
        let (mut names, mut missing, mut unknown) = (0, Vec::new(), Vec::new());
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).expect("the crates folder is readable") {
                let path = entry.expect("the crates folder is readable").path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|e| e == "rs" || e == "wgsl") {
                    let text = std::fs::read_to_string(&path).expect("a source file is UTF-8");
                    let file = path.strip_prefix(&crates).expect("a file of the crates folder");
                    let file: Vec<_> = file.iter().map(|part| part.to_string_lossy()).collect();
                    let owed = missing_credits(&file.join("/"), &text, &credited);
                    names += owed.0;
                    missing.extend(owed.1);
                    unknown.extend(owed.2);
                }
            }
        }
        missing.sort();
        unknown.sort();
        assert!(names > 1000, "the files' notices were not read: {names} names");
        assert!(
            missing.is_empty(),
            "add each file to its author's row in NOTICE.md, \"Authors of the ported code\": {missing:#?}"
        );
        assert!(
            unknown.is_empty(),
            "words of the notices that no list has. A person: a row in NOTICE.md and a place in AUTHORS \
             (ui/about/credits.rs); their second name: SECOND_NAMES; a viewer's project: OTHER_NAMES \
             (credits.rs); any other word: WORDS: {unknown:#?}"
        );
    }
}
