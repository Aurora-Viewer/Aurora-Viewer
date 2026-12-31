//! The palette's calculator: what is typed and reads as math (`1+1`,
//! `sqrt(2)*3`) puts its result in front of the list, and Enter copies it.
//! The grammar is the chat command's (`cmdline/calc.rs`), computed in `f64`;
//! only what is typed and how a result is written are read here.

use super::Action;
use super::entries::{Entry, Run};
use aurora_i18n::tr;

/// The most typed that is read as math: an expression is short, and a page
/// of text pasted in the field costs nothing.
const LONGEST: usize = 256;
/// Brackets open at once at most, each a few calls deep.
const DEEPEST: usize = 32;
/// Whole numbers up to here are exact in `f64` (2^53).
const EXACT: f64 = 9_007_199_254_740_992.0;
/// Digits a result with decimals is rounded to: `0.1+0.2` is 0.3.
const DIGITS: i32 = 12;

/// The row of the result, when `typed` is something to compute.
pub(super) fn answer(typed: &str) -> Option<Entry> {
    let result = digits(result(typed)?);
    let run = Run::Act(Action::Copy {
        text: aurora_i18n::number_text(&result),
        shown: grouped(&result),
    });
    let name = format!("= {}", grouped(&result));
    Some(Entry::new(
        "answer:calc".to_owned(),
        "calculator-filled",
        &name,
        tr!("command-search-calc-copy"),
        run,
    ))
}

/// What `typed` comes to: nothing for a number, a constant or a name alone,
/// for what is not finished, or without a result (a division by zero).
fn result(typed: &str) -> Option<f64> {
    if typed.len() > LONGEST || typed.bytes().filter(|b| *b == b'(').count() > DEEPEST {
        return None;
    }
    let typed = ascii(typed);
    in_separators(&typed, tr!("number-decimal-separator"), tr!("number-thousands-separator"))
}

/// `typed` as the grammar reads it, else with the language's own separators:
/// `max(1,5)` stays two numbers where `1,5+2` is one and a half and two.
fn in_separators(typed: &str, decimal: &str, thousands: &str) -> Option<f64> {
    let read = |text: &str| {
        let (value, computed) = crate::cmdline::calc::eval_precise(text)?;
        computed.then_some(value)
    };
    read(typed).or_else(|| read(&as_the_grammar_writes(typed, decimal, thousands)?))
}

/// The signs a keyboard, a Japanese input method or a copied text writes in
/// another way, one for one.
pub(super) fn ascii(typed: &str) -> String {
    let sign = |c: char| match c {
        '×' => '*',
        '÷' => '/',
        '−' => '-',
        '\u{3000}' => ' ',
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(u32::from(c) - 0xFEE0).unwrap_or(c),
        _ => c,
    };
    typed.chars().map(sign).collect()
}

/// `text` with a dot for the language's decimal separator and without its
/// separators of thousands. The comma between the two numbers of a function
/// stays: `max(1,5)+0,5`. `None` where nothing tells which comma that is. A
/// language that groups with a space that does not break is typed with a
/// plain one.
fn as_the_grammar_writes(text: &str, decimal: &str, thousands: &str) -> Option<String> {
    let space = |c: char| if matches!(c, '\u{A0}' | '\u{202F}') { ' ' } else { c };
    let (decimal, thousands) = (decimal.chars().next()?, space(thousands.chars().next()?));
    let chars: Vec<char> = text.chars().map(space).collect();
    let digit = |at: usize| chars.get(at).is_some_and(char::is_ascii_digit);
    let grouping = |at: usize| chars[at] == thousands && at > 0 && digit(at - 1) && (1..=3).all(|n| digit(at + n)) && !digit(at + 4);
    let in_a_number = |at: usize| (decimal == ',' && at > 0 && digit(at - 1) && digit(at + 1)) || grouping(at);
    let mut between = Vec::new();
    for commas in commas_of_calls(&chars) {
        let apart: Vec<usize> = commas.iter().copied().filter(|&at| !in_a_number(at)).collect();
        between.push(match (commas.as_slice(), apart.as_slice()) {
            (&[only], _) | (_, &[only]) => only,
            // `max(1,5,2,5)`
            (&[_, middle, _], &[]) => middle,
            _ => return None,
        });
    }
    let write = |at: usize| match chars[at] {
        _ if between.contains(&at) => Some(','),
        _ if grouping(at) => None,
        c if c == decimal => Some('.'),
        c => Some(c),
    };
    Some((0..chars.len()).filter_map(write).collect())
}

/// The commas of each function of two numbers, without those of the brackets
/// inside it.
fn commas_of_calls(chars: &[char]) -> Vec<Vec<usize>> {
    let mut calls = Vec::new();
    let mut open: Vec<Option<Vec<usize>>> = Vec::new();
    for (at, c) in chars.iter().enumerate() {
        match c {
            '(' => {
                let before: String = chars[..at].iter().rev().skip_while(|c| **c == ' ').take(5).collect();
                let before = before.to_ascii_uppercase();
                let two = ["XAM", "NIM", "2NATA"].iter().any(|name| before.starts_with(name));
                open.push(two.then(Vec::new));
            }
            ')' => calls.extend(open.pop().flatten()),
            ',' => {
                if let Some(Some(commas)) = open.last_mut() {
                    commas.push(at);
                }
            }
            _ => {}
        }
    }
    calls
}

/// A result in full while it is readable, with an exponent past that; with
/// a dot, as the program writes numbers.
fn digits(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < EXACT {
        // (-0 is 0)
        return format!("{:.0}", value + 0.0);
    }
    let rounded = format!("{:.*e}", (DIGITS - 1) as usize, value);
    let (mantissa, exponent) = rounded.split_once('e').unwrap_or((&rounded, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    if (-6..15).contains(&exponent) {
        let decimals = usize::try_from(DIGITS - 1 - exponent).unwrap_or(0);
        trimmed(&format!("{value:.decimals$}")).to_owned()
    } else {
        format!("{}e{exponent}", trimmed(mantissa))
    }
}

/// Without the zeros that end its decimals.
fn trimmed(number: &str) -> &str {
    if number.contains('.') {
        number.trim_end_matches('0').trim_end_matches('.')
    } else {
        number
    }
}

/// `number` as the language writes it, thousands apart.
fn grouped(number: &str) -> String {
    let (sign, number) = number.strip_prefix('-').map_or(("", number), |rest| ("-", rest));
    let whole = number.find(|c: char| !c.is_ascii_digit()).unwrap_or(number.len());
    let (whole, rest) = number.split_at(whole);
    let whole = whole.parse().map_or_else(|_| whole.to_owned(), aurora_i18n::integer);
    format!("{sign}{whole}{}", aurora_i18n::number_text(rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENGLISH: (&str, &str) = (".", ",");
    const FRENCH: (&str, &str) = (",", "\u{A0}");
    const GERMAN: (&str, &str) = (",", ".");

    fn read(typed: &str, (decimal, thousands): (&str, &str)) -> Option<String> {
        in_separators(&ascii(typed), decimal, thousands).map(digits)
    }

    #[test]
    fn math_has_a_result() {
        for (typed, result) in [
            ("1+1", "2"),
            (" 2 * (3 + 4) ", "14"),
            ("1234567*2", "2469134"),
            ("0.1+0.2", "0.3"),
            ("10/4", "2.5"),
            ("1/3", "0.333333333333"),
            ("2^10", "1024"),
            ("2^52", "4503599627370496"),
            ("7%3", "1"),
            ("5-5", "0"),
            ("0*-1", "0"),
            ("1-1.25", "-0.25"),
            ("sin(30)", "0.5"),
            ("sin(180)", "0"),
            ("sqrt(16)", "4"),
            ("2*pi", "6.28318530718"),
            ("max(1,5)", "5"),
            ("2^100", "1.26765060023e30"),
            ("1/10^9", "1e-9"),
            ("=3*3", "9"),
        ] {
            assert_eq!(read(typed, ENGLISH).as_deref(), Some(result), "{typed}");
        }
    }

    #[test]
    fn anything_else_stays_a_search() {
        let deep = format!("{}1+1{}", "(".repeat(40), ")".repeat(40));
        let long = "1+".repeat(4000) + "1";
        for typed in [
            "",
            " ",
            "5",
            "-5",
            "1.5",
            "1e3",
            "pi",
            "sin",
            "sqrt2",
            "(5)",
            "2+",
            "2*(3",
            "1/0",
            "0/0",
            "1/(1/0)",
            "min(0/0,5)",
            "tan(90)",
            "sqrt(-1)",
            "9^9^9^9",
            "3-4 people",
            "t 20s",
            "t 20:20",
            "c++",
            "24/7 club",
            ":inv",
            ":1+1",
            "ui 2-3",
            "a+b",
            "2 2",
            "1 000",
            &deep,
            &long,
        ] {
            assert_eq!(result(typed), None, "{typed}");
        }
    }

    #[test]
    fn a_language_s_own_separators_are_read() {
        assert_eq!(read("1,5+2", FRENCH).as_deref(), Some("3.5"));
        assert_eq!(read("1.5+2", FRENCH).as_deref(), Some("3.5"), "the usual dot too");
        assert_eq!(read("max(1,5)", FRENCH).as_deref(), Some("5"), "two numbers");
        assert_eq!(read("1 234,5*2", FRENCH).as_deref(), Some("2469"));
        assert_eq!(read("1\u{A0}234\u{202F}567+1", FRENCH).as_deref(), Some("1234568"));
        assert_eq!(read("1.234,5*2", GERMAN).as_deref(), Some("2469"));
        assert_eq!(read("1,234*2", ENGLISH).as_deref(), Some("2468"));
        assert_eq!(read("1,5+2", ENGLISH), None);
        assert_eq!(read("12,34*2", ENGLISH), None);
        assert_eq!(read("2 2+1", FRENCH), None);
        assert_eq!(
            read("1.234+0,5", GERMAN).as_deref(),
            Some("1234.5"),
            "a dot beside a decimal comma groups"
        );
        assert_eq!(read("1.5+0,5", GERMAN).as_deref(), Some("2"));
    }

    #[test]
    fn the_comma_between_two_numbers_stays_beside_the_language_s_own() {
        for (typed, language, result) in [
            ("max(1,5)+0,5", FRENCH, Some("5.5")),
            ("0,5+max(1, 5)", FRENCH, Some("5.5")),
            ("max(1,5, 2)", FRENCH, Some("2")),
            ("max(1,5,2,5)", FRENCH, Some("2.5")),
            ("max((1,5+2),3)+0,5", FRENCH, Some("4")),
            ("min(max(1,5),3)+sqrt(2,25)", FRENCH, Some("4.5")),
            ("atan2 (0,1)+0,5", FRENCH, Some("0.5")),
            ("max(1.000,5 , 2)*1", GERMAN, Some("1000.5")),
            ("max(1,100)+1,000", ENGLISH, Some("1100")),
            ("max(1,000,2)", ENGLISH, Some("1000")),
            // which comma parts them, nothing tells
            ("max(1,5,2)", FRENCH, None),
            ("max(1,5,2)", ENGLISH, None),
            ("max()+1,5", FRENCH, None),
        ] {
            assert_eq!(read(typed, language).as_deref(), result, "{typed}");
        }
    }

    #[test]
    fn signs_of_other_keyboards_are_read() {
        assert_eq!(read("１２＋３", ENGLISH).as_deref(), Some("15"));
        assert_eq!(read("（１＋２）　×　３", ENGLISH).as_deref(), Some("9"));
        assert_eq!(read("6÷4−1", ENGLISH).as_deref(), Some("0.5"));
    }

    /// What is copied can be typed again, and pasted in a number field.
    #[test]
    fn a_result_is_grouped_where_it_is_read_and_not_where_it_is_copied() {
        let entry = answer("1234567*2+0.5").expect("a result");
        let shown = format!("{}{}", aurora_i18n::integer(2_469_134), aurora_i18n::number_text(".5"));
        assert_eq!(entry.name, format!("= {shown}"));
        let text = aurora_i18n::number_text("2469134.5");
        assert_eq!(aurora_i18n::parse_number(&text), Some(2_469_134.5));
        assert_eq!(entry.run, Run::Act(Action::Copy { text, shown }));
        assert_eq!(grouped("-0.25"), aurora_i18n::number_text("-0.25"));
        assert_eq!(grouped("-1000"), aurora_i18n::integer(-1000));
        assert_eq!(grouped("1.5e30"), aurora_i18n::number_text("1.5e30"));
    }
}
