//! The release notes of the update window, read from the Markdown body
//! GitHub generates for a release (`.github/release.yml`): its categories
//! and the titles of the pull requests merged, each with a link to its
//! pull request. Left out: the preamble the release workflow puts first
//! (the disclaimer and the support links, which the viewer shows elsewhere),
//! the authors, the new contributors and the full changelog link, which
//! the release page keeps ("What's new" opens it). Hand-written Markdown
//! keeps its headings, lists and paragraphs, as text.

use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};

/// Where GitHub's generated notes start, after the release workflow's
/// preamble.
const GENERATED: &str = "<!-- Release notes generated";
/// The headings GitHub writes around the categories, and the section of
/// the new contributors.
const CHANGED: &str = "What's Changed";
const NEW_CONTRIBUTORS: &str = "New Contributors";
const FULL_CHANGELOG: &str = "Full Changelog";
/// The only pages an item links to.
const PULL_HOST: &str = "https://github.com/";

/// A block of the notes, in their order.
#[derive(Debug, PartialEq)]
pub(super) enum Block {
    Heading(Heading),
    Item(Item),
    Text(String),
}

#[derive(Debug, PartialEq)]
pub(super) enum Heading {
    /// A category of `.github/release.yml`, said in the user's language.
    Category(Category),
    /// Any other heading, as written, without its leading emoji.
    Text(String),
}

impl Heading {
    pub(super) fn text(&self) -> &str {
        match self {
            Self::Category(category) => category.label(),
            Self::Text(text) => text,
        }
    }
}

/// The categories of `.github/release.yml`, in its order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Category {
    Breaking,
    Features,
    Fixes,
    Performance,
    Maintenance,
    Documentation,
    Other,
}

impl Category {
    /// The category of a heading of `.github/release.yml`, its emoji left
    /// out.
    fn of(title: &str) -> Option<Self> {
        Some(match title.to_ascii_lowercase().as_str() {
            "breaking changes" => Self::Breaking,
            "new features" => Self::Features,
            "fixes" => Self::Fixes,
            "performance" => Self::Performance,
            "maintenance" => Self::Maintenance,
            "documentation" => Self::Documentation,
            "other changes" => Self::Other,
            _ => return None,
        })
    }

    fn label(self) -> &'static str {
        match self {
            Self::Breaking => aurora_i18n::tr!("update-notes-breaking"),
            Self::Features => aurora_i18n::tr!("update-notes-features"),
            Self::Fixes => aurora_i18n::tr!("update-notes-fixes"),
            Self::Performance => aurora_i18n::tr!("update-notes-performance"),
            Self::Maintenance => aurora_i18n::tr!("update-notes-maintenance"),
            Self::Documentation => aurora_i18n::tr!("update-notes-docs"),
            Self::Other => aurora_i18n::tr!("update-notes-other"),
        }
    }
}

/// An entry of a list: a pull request's title, or a hand-written line.
#[derive(Debug, PartialEq)]
pub(super) struct Item {
    pub(super) text: String,
    /// The pull request it comes from: its number and its page.
    pub(super) pull: Option<(u32, String)>,
}

/// The blocks of a release's notes. Empty when nothing is left to show.
pub(super) fn parse(body: &str) -> Vec<Block> {
    let body = body.find(GENERATED).map_or(body, |at| &body[at..]);
    let mut blocks = Vec::new();
    let mut text = String::new();
    let mut quote = 0usize;
    let mut items = 0usize;
    let mut skipping = false;
    for event in Parser::new_ext(body, Options::empty()) {
        match event {
            Event::Start(Tag::BlockQuote(_)) => quote += 1,
            Event::End(TagEnd::BlockQuote(_)) => quote = quote.saturating_sub(1),
            _ if quote > 0 => {}
            Event::Start(Tag::Heading { .. }) => text.clear(),
            Event::End(TagEnd::Heading(level)) => {
                let title = std::mem::take(&mut text);
                let title = title.trim_start_matches(|c: char| !c.is_alphanumeric()).trim();
                if level <= HeadingLevel::H2 {
                    // a section of its own: the new contributors' is left out
                    skipping = title.eq_ignore_ascii_case(NEW_CONTRIBUTORS);
                    if skipping || title.eq_ignore_ascii_case(CHANGED) {
                        continue;
                    }
                }
                if !skipping && !title.is_empty() {
                    blocks.push(Block::Heading(
                        Category::of(title).map_or_else(|| Heading::Text(title.to_owned()), Heading::Category),
                    ));
                }
            }
            _ if skipping => {}
            Event::Start(Tag::Item) => {
                // an item's own text ends where a list inside it starts
                if items > 0 {
                    push_item(&mut blocks, &mut text);
                }
                items += 1;
            }
            Event::End(TagEnd::Item) => {
                push_item(&mut blocks, &mut text);
                items = items.saturating_sub(1);
            }
            Event::Start(Tag::Paragraph) if items == 0 => text.clear(),
            Event::End(TagEnd::Paragraph) if items == 0 => {
                let paragraph = std::mem::take(&mut text);
                let paragraph = paragraph.trim();
                if !paragraph.is_empty() && !paragraph.starts_with(FULL_CHANGELOG) {
                    blocks.push(Block::Text(paragraph.to_owned()));
                }
            }
            Event::Text(part) | Event::Code(part) => text.push_str(&part),
            // a comment is left out; any other tag reads as written
            Event::InlineHtml(html) if !html.starts_with("<!--") => text.push_str(&html),
            Event::SoftBreak | Event::HardBreak => text.push(' '),
            _ => {}
        }
    }
    blocks
}

fn push_item(blocks: &mut Vec<Block>, text: &mut String) {
    let line = std::mem::take(text);
    let line = line.trim();
    if !line.is_empty() {
        blocks.push(Block::Item(item(line)));
    }
}

/// An item of GitHub's notes, `feat(area): title by @author in <pull
/// request>`: the title, from a capital, and the pull request.
fn item(line: &str) -> Item {
    let (text, pull) = match line.rsplit_once(" in https://") {
        Some((text, path)) => match pull_request(path) {
            Some(pull) => (text, Some(pull)),
            None => (line, None),
        },
        None => (line, None),
    };
    let text = match text.rsplit_once(" by @") {
        Some((title, author)) if pull.is_some() && !author.contains(char::is_whitespace) => title,
        _ => text,
    };
    Item {
        text: capitalised(without_type(text)),
        pull,
    }
}

/// The number and page of a pull request of `github.com`, from its URL
/// without `https://`.
fn pull_request(path: &str) -> Option<(u32, String)> {
    let url = format!("https://{path}");
    let (_, number) = url.strip_prefix(PULL_HOST)?.rsplit_once("/pull/")?;
    Some((number.parse().ok()?, url))
}

/// A title without its conventional commit type, `fix(render): `.
fn without_type(title: &str) -> &str {
    let Some((kind, rest)) = title.split_once(": ") else {
        return title;
    };
    let kind = kind.strip_suffix('!').unwrap_or(kind);
    let (name, area) = match kind.split_once('(') {
        Some((name, area)) => (name, area.strip_suffix(')')),
        None => (kind, Some("")),
    };
    let typed = !name.is_empty()
        && name.chars().all(|c| c.is_ascii_lowercase())
        && area.is_some_and(|area| area.chars().all(|c| c.is_ascii_alphanumeric() || "-_, ".contains(c)));
    if typed { rest } else { title }
}

fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pull(number: u32) -> Option<(u32, String)> {
        Some((number, format!("https://github.com/Aurora-Viewer/Aurora-Viewer/pull/{number}")))
    }

    fn entry(text: &str, number: u32) -> Block {
        Block::Item(Item {
            text: text.into(),
            pull: pull(number),
        })
    }

    /// The body of a release as the release workflow and GitHub write it.
    #[test]
    fn generated_notes_keep_their_categories_and_titles_only() {
        let body = "\
> This software is not provided or supported by the makers of the grid.

Support: [issues](https://github.com/Aurora-Viewer/Aurora-Viewer/issues) · [Discord](https://example.invalid/)



<!-- Release notes generated using configuration in .github/release.yml at v0.3.0 -->

## What's Changed
### ✨ New features
* feat(ui): crash reports name the CPU by @someone in https://github.com/Aurora-Viewer/Aurora-Viewer/pull/12
### 🐛 Fixes
* fix(render): no \"not responding\" box while <Tab> is held by @other-one in https://github.com/Aurora-Viewer/Aurora-Viewer/pull/34
* build(deps): bump a crate from 1 to 2 by @dependabot[bot] in https://github.com/Aurora-Viewer/Aurora-Viewer/pull/56
### Other changes
* chore: tidy by @someone in https://github.com/Aurora-Viewer/Aurora-Viewer/pull/78

## New Contributors
* @other-one made their first contribution in https://github.com/Aurora-Viewer/Aurora-Viewer/pull/34

**Full Changelog**: https://github.com/Aurora-Viewer/Aurora-Viewer/compare/v0.2.0...v0.3.0
";
        assert_eq!(
            parse(body),
            vec![
                Block::Heading(Heading::Category(Category::Features)),
                entry("Crash reports name the CPU", 12),
                Block::Heading(Heading::Category(Category::Fixes)),
                entry("No \"not responding\" box while <Tab> is held", 34),
                entry("Bump a crate from 1 to 2", 56),
                Block::Heading(Heading::Category(Category::Other)),
                entry("Tidy", 78),
            ]
        );
    }

    /// Notes written by hand, with no generated part: everything stays, as
    /// text, and only a pull request of github.com becomes a link.
    #[test]
    fn hand_written_notes_stay_as_written() {
        let body = "\
A **quieter** release.

### 🧪 Try it
- Snow on the login screen
  - and on the update window
- A line in https://example.invalid/pull/9
- Ratio: 2 by @night in https://github.com/Aurora-Viewer/Aurora-Viewer/issues/3
";
        assert_eq!(
            parse(body),
            vec![
                Block::Text("A quieter release.".into()),
                Block::Heading(Heading::Text("Try it".into())),
                Block::Item(Item {
                    text: "Snow on the login screen".into(),
                    pull: None
                }),
                Block::Item(Item {
                    text: "And on the update window".into(),
                    pull: None
                }),
                Block::Item(Item {
                    text: "A line in https://example.invalid/pull/9".into(),
                    pull: None
                }),
                Block::Item(Item {
                    text: "Ratio: 2 by @night in https://github.com/Aurora-Viewer/Aurora-Viewer/issues/3".into(),
                    pull: None
                }),
            ]
        );
    }

    #[test]
    fn a_title_loses_its_commit_type_only() {
        for (title, expected) in [
            ("feat(build-tools): LiveMesh cards", "LiveMesh cards"),
            ("fix!: a breaking fix", "a breaking fix"),
            ("refactor(ui, chat): one rule", "one rule"),
            ("Note: a sentence", "Note: a sentence"),
            ("fix(Render): capital area", "capital area"),
            ("see this: a colon", "see this: a colon"),
            ("no colon at all", "no colon at all"),
        ] {
            assert_eq!(without_type(title), expected, "{title}");
        }
    }

    #[test]
    fn nothing_left_reads_as_no_notes() {
        assert!(parse("").is_empty());
        assert!(parse("<!-- Release notes generated -->\n\n**Full Changelog**: https://github.com/x/y/compare/a...b").is_empty());
    }
}
