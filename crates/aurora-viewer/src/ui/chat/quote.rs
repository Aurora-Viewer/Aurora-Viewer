//! Quotes in a conversation: what the message menu's Quote puts in the
//! field, and how the quoted lines of a message are drawn.
//!
//! Aurora's own: neither Firestorm, Alchemy nor the Second Life viewer has a
//! Quote in its chat. The message sent is plain text, a "> " before each
//! quoted line and the answer under them, as people quote by hand: every
//! viewer shows it as it reads. Aurora draws the same lines as a quote, set
//! in behind a bar, whoever wrote them and in whichever viewer.

use super::{LineEnv, Mark, chat_text_marked, select, volume_prefix};
use crate::ui::bidi::rtl_paragraph;
use crate::ui::fonts::TextEmphasis;
use crate::world::{ChatKind, ChatLine};
use egui::Color32;

/// What opens a quoted line. The space counts: ">_<" and ">:(" are faces.
const SIGN: &str = "> ";
/// How far the quoted text is set in, its bar included.
const INDENT: i8 = 10;
/// Width of the bar.
const BAR: f32 = 3.0;

/// Whether a line of this kind can quote: what a resident typed. A script's
/// "> Option A" is drawn as it is written, like the viewer's notices.
fn quotes(kind: ChatKind) -> bool {
    !kind.is_automated() && !kind.is_card()
}

/// The volume `line_body` writes before a shouted or whispered text in the
/// Bubbles and Legacy styles and in the list, and the text itself: a quote
/// opens the text, not the line.
fn after_volume(kind: ChatKind, text: &str) -> (&str, &str) {
    text.split_at(if text.starts_with(volume_prefix(kind)) {
        volume_prefix(kind).len()
    } else {
        0
    })
}

/// Lines of a message that follow each other, quoted or not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Block<'a> {
    Text(&'a str),
    /// With the signs of its lines.
    Quote(&'a str),
}

/// `text` cut where its quotes start and end: put end to end with a line
/// break between them, the blocks are the text.
fn blocks(text: &str) -> Vec<Block<'_>> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut at = 0;
    let mut quoted = text.starts_with(SIGN);
    let block = |quoted: bool, text| if quoted { Block::Quote(text) } else { Block::Text(text) };
    for line in text.split('\n') {
        if line.starts_with(SIGN) != quoted {
            out.push(block(quoted, &text[start..at - 1]));
            start = at;
            quoted = !quoted;
        }
        at += line.len() + 1;
    }
    out.push(block(quoted, &text[start..]));
    out
}

/// What the message `text` shows before its first quote (its `volume`, the
/// words that come first, or both on one row), and the blocks after it.
fn opening<'a, 'b>(text: &'a str, volume: &'a str, blocks: &'b [Block<'a>]) -> (&'a str, &'b [Block<'a>]) {
    match blocks {
        [Block::Text(said), rest @ ..] => (&text[..volume.len() + said.len()], rest),
        all => (volume, all),
    }
}

/// The lines of `text` its author wrote: those it quotes are left out, or
/// lose their sign when it holds nothing else.
fn own_lines(text: &str) -> Vec<&str> {
    let filled = |line: &&str| !line.is_empty();
    let lines = || text.split('\n');
    let own: Vec<&str> = lines().filter(|l| !l.starts_with(SIGN)).map(str::trim).filter(filled).collect();
    if !own.is_empty() {
        return own;
    }
    lines().map(|l| l.strip_prefix(SIGN).unwrap_or(l).trim()).filter(filled).collect()
}

/// What Quote puts in the field for a message of `kind` that says `text`:
/// each of its lines quoted, and a line break for the answer to go under
/// them. What a resident's message itself quotes is left out, so that an
/// answer to an answer does not carry the whole conversation along.
pub(super) fn of(kind: ChatKind, text: &str) -> String {
    let lines = if quotes(kind) {
        own_lines(text)
    } else {
        text.split('\n').map(str::trim).filter(|l| !l.is_empty()).collect()
    };
    lines.into_iter().map(|line| format!("{SIGN}{line}\n")).collect()
}

/// A message in a few words, for the list of conversations: its answer
/// rather than what it quotes.
pub(super) fn answer(kind: ChatKind, text: &str) -> String {
    if !quotes(kind) {
        return text.to_owned();
    }
    let (volume, said) = after_volume(kind, text);
    format!("{volume}{}", own_lines(said).join(" "))
}

/// The width of a message of `kind`, its quotes set in: `measure` gives a
/// text's, within the width it is handed.
pub(super) fn width(kind: ChatKind, text: &str, max: f32, measure: impl Fn(&str, f32) -> f32) -> f32 {
    if !quotes(kind) {
        return measure(text, max);
    }
    let indent = f32::from(INDENT);
    let (volume, said) = after_volume(kind, text);
    let blocks = blocks(said);
    let (first, rest) = opening(text, volume, &blocks);
    rest.iter()
        .flat_map(|block| match block {
            Block::Text(text) => vec![measure(text, max)],
            Block::Quote(text) => text
                .split('\n')
                .map(|line| measure(&line[SIGN.len()..], max - indent) + indent)
                .collect(),
        })
        .fold(measure(first, max), f32::max)
}

/// A resident's message in the conversation's row: `chat_text_marked`, its
/// quoted lines drawn as a quote. After a name on the same row (the Compact
/// style, the plain text lines) or the volume before the text, a quote
/// starts on the row under it.
#[allow(clippy::too_many_arguments)]
pub(super) fn message(
    ui: &mut egui::Ui,
    env: &mut LineEnv,
    line: &ChatLine,
    text: &str,
    size: f32,
    color: Color32,
    emphasis: TextEmphasis,
    mark: Option<Mark>,
) {
    let high_contrast = env.p.high_contrast;
    let mut say = |ui: &mut egui::Ui, text: &str, color: Color32| {
        chat_text_marked(
            ui,
            env.p,
            env.emoji,
            env.world,
            line.wording(env.names),
            env.want_names,
            text,
            size,
            color,
            emphasis,
            mark,
        );
    };
    let (volume, said) = after_volume(line.kind, text);
    let blocks = if quotes(line.kind) { blocks(said) } else { Vec::new() };
    if !blocks.iter().any(|b| matches!(b, Block::Quote(_))) {
        say(ui, text, color);
        return;
    }
    let (first, blocks) = opening(text, volume, &blocks);
    let open = |ui: &mut egui::Ui, say: &mut dyn FnMut(&mut egui::Ui, &str, Color32)| {
        // (not the line breaks: a blank line before a quote is drawn)
        let shown = first.trim_end_matches(' ');
        if !shown.is_empty() {
            say(ui, shown, color);
        }
        // (its last spaces, and the line break before the quote)
        select::unseen(&first[shown.len()..]);
        if !said.starts_with(SIGN) {
            select::unseen("\n");
        }
    };
    let continued = crate::ui::emoji::continued(ui);
    if continued {
        open(ui, &mut say);
        // under what the row holds: a name, a text (one that ends with a
        // blank line leaves the cursor at the left of that line)
        if !first.is_empty() || ui.cursor().left() > ui.max_rect().left() + 0.5 {
            ui.end_row();
        }
    }
    ui.vertical(|ui| {
        // the answer a little apart from what it answers
        ui.spacing_mut().item_spacing.y = 4.0;
        if !continued {
            open(ui, &mut say);
        }
        for (i, block) in blocks.iter().enumerate() {
            if i > 0 {
                select::unseen("\n");
            }
            match block {
                // (a break that ends the message, or an empty line alone
                // between two quotes)
                Block::Text("") => {}
                Block::Text(text) => say(ui, text, color),
                Block::Quote(text) => {
                    // the message's own colour, whatever gives it (the
                    // sender, a contact set, the history, my bubbles), held
                    // back; not for who needs the contrast
                    let dim = if high_contrast { color } else { color.gamma_multiply(0.72) };
                    quote(ui, text, dim, &mut say);
                }
            }
        }
    });
}

/// The lines of a quote behind one bar, on the side they are read from.
fn quote(ui: &mut egui::Ui, text: &str, color: Color32, say: &mut dyn FnMut(&mut egui::Ui, &str, Color32)) {
    let quoted = |line: &str| !line[SIGN.len()..].trim().is_empty();
    // (a link alone whose card took its place, `previews::text`)
    if !text.split('\n').any(quoted) {
        select::unseen(text);
        return;
    }
    let rtl = rtl_paragraph(&text[SIGN.len()..]);
    let margin = egui::Margin {
        left: if rtl { 0 } else { INDENT },
        right: if rtl { INDENT } else { 0 },
        ..egui::Margin::ZERO
    };
    let rect = egui::Frame::new()
        .inner_margin(margin)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (i, line) in text.split('\n').enumerate() {
                if i > 0 {
                    select::unseen("\n");
                }
                let (sign, said) = line.split_at(SIGN.len());
                select::unseen(sign);
                if quoted(line) {
                    say(ui, said, color);
                } else {
                    select::unseen(said);
                }
            }
        })
        .response
        .rect;
    let x = if rtl { rect.right() - BAR * 0.5 } else { rect.left() + BAR * 0.5 };
    ui.painter()
        .vline(x, rect.y_range(), egui::Stroke::new(BAR, color.gamma_multiply(0.6)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_net::ChatType;

    #[test]
    fn a_text_is_cut_where_its_quotes_start_and_end() {
        use Block::{Quote, Text};
        for (text, expected) in [
            ("hello", vec![Text("hello")]),
            ("", vec![Text("")]),
            ("> a", vec![Quote("> a")]),
            ("> a\nb", vec![Quote("> a"), Text("b")]),
            ("> a\n> b\nc\nd\n> e", vec![Quote("> a\n> b"), Text("c\nd"), Quote("> e")]),
            ("a\n> b\n", vec![Text("a"), Quote("> b"), Text("")]),
            ("> é\n\nb", vec![Quote("> é"), Text("\nb")]),
            // a face, a comparison, a sign with nothing after it
            (">_<\n>:(\n3 > 2\n>", vec![Text(">_<\n>:(\n3 > 2\n>")]),
        ] {
            let cut = blocks(text);
            assert_eq!(cut, expected, "{text:?}");
            let whole: Vec<&str> = cut
                .iter()
                .map(|b| match b {
                    Text(t) | Quote(t) => *t,
                })
                .collect();
            assert_eq!(whole.join("\n"), text);
        }
    }

    #[test]
    fn quote_writes_each_line_then_a_break_for_the_answer() {
        let of = |text| of(ChatKind::Im, text);
        assert_eq!(of("hello"), "> hello\n");
        assert_eq!(of("one\n\n  two \n"), "> one\n> two\n");
        // what the message quotes stays behind
        assert_eq!(of("> the question\nthe answer"), "> the answer\n");
        // a message that only quotes: its words, quoted once
        assert_eq!(of("> the question"), "> the question\n");
        assert_eq!(of(">_< oh no"), "> >_< oh no\n");
        // an object does not quote: nothing it says is left out
        assert_eq!(
            super::of(ChatKind::ObjectIm, "> Option A\n\nChoose one"),
            "> > Option A\n> Choose one\n"
        );
    }

    #[test]
    fn the_answer_of_a_message_is_a_residents_only() {
        let text = "> the question\nthe answer\nand more";
        assert_eq!(answer(ChatKind::Im, text), "the answer and more");
        assert_eq!(answer(ChatKind::OWN, "> the question"), "the question");
        let shout = ChatKind::Local(ChatType::Shout);
        let volume = volume_prefix(shout);
        assert_eq!(answer(shout, &format!("{volume}{text}")), format!("{volume}the answer and more"));
        for kind in [ChatKind::ObjectIm, ChatKind::Object(ChatType::Normal), ChatKind::System] {
            assert_eq!(answer(kind, text), text, "{kind:?}");
        }
    }

    #[test]
    fn a_quote_is_as_wide_as_its_text_and_its_indent() {
        let measure = |text: &str, max: f32| (text.chars().count() as f32 * 10.0).min(max);
        let indent = f32::from(INDENT);
        assert_eq!(width(ChatKind::Im, "> abcd\nab", 200.0, measure), 40.0 + indent);
        assert_eq!(width(ChatKind::Im, "> ab\nabcdef", 200.0, measure), 60.0);
        assert_eq!(width(ChatKind::Im, "> abcdefgh\nab", 50.0, measure), 50.0);
        assert_eq!(width(ChatKind::ObjectIm, "> ab", 200.0, measure), 40.0);
        // the volume over the quote, or before the text on its row
        let whisper = ChatKind::Local(ChatType::Whisper);
        let volume = volume_prefix(whisper);
        let label = volume.chars().count() as f32 * 10.0;
        assert_eq!(width(whisper, &format!("{volume}> a\nb"), 2000.0, measure), label);
        assert_eq!(width(whisper, &format!("{volume}ab\n> a"), 2000.0, measure), label + 20.0);
    }
}
