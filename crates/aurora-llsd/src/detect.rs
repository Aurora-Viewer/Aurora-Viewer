// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] llcommon/llsdserialize.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! Reading LLSD whose format the sender chose.
//!
//! Port of `LLSDSerialize::deserialize` (Second Life viewer,
//! indra/llcommon/llsdserialize.cpp, originally LGPL 2.1): a first line
//! `<? LLSD/Binary ?>`, `<? LLSD/XML ?>` or `<? llsd/notation ?>` names the
//! format, whatever its case and spacing; without one, a document that starts
//! with `<` is XML and any other is notation.

use crate::{Llsd, LlsdError, from_binary, from_notation, from_xml};

/// The serializations of LLSD.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Xml,
    Binary,
    Notation,
}

/// The format of `data`, and its value without the header line.
///
/// A byte order mark and blanks ahead of the document are skipped: the XML
/// parser already accepts them, where the Second Life viewer's reader does
/// not.
pub fn detect(data: &[u8]) -> (Format, &[u8]) {
    let data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data).trim_ascii_start();
    if let Some((name, value)) = header(data) {
        for (known, format) in [
            (b"LLSD/Binary".as_slice(), Format::Binary),
            (b"LLSD/XML", Format::Xml),
            (b"llsd/notation", Format::Notation),
        ] {
            if name.eq_ignore_ascii_case(known) {
                return (format, value);
            }
        }
    }
    if data.starts_with(b"<") {
        (Format::Xml, data)
    } else {
        (Format::Notation, data)
    }
}

/// MAX_HDR_LEN: a longer first line is no LLSD header.
const MAX_HEADER: usize = 20;

/// The name in a `<? name ?>` header, and what follows it.
fn header(data: &[u8]) -> Option<(&[u8], &[u8])> {
    let inner = data.strip_prefix(b"<?")?;
    let end = inner[..inner.len().min(MAX_HEADER)].windows(2).position(|w| w == b"?>")?;
    Some((inner[..end].trim_ascii(), inner[end + 2..].trim_ascii_start()))
}

/// Parse an LLSD document in the format it is written in, within that
/// format's own limits ([`from_xml`], [`from_binary`], [`from_notation`]).
pub fn deserialize(data: &[u8]) -> Result<Llsd, LlsdError> {
    match detect(data) {
        (Format::Xml, value) => from_xml(value),
        (Format::Binary, value) => from_binary(value).map(|(value, _)| value),
        (Format::Notation, value) => from_notation(value),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{llsd_map, to_binary, to_notation, to_serialized_xml, to_xml};

    fn value() -> Llsd {
        llsd_map! {
            "version" => 2,
            "tooltip" => "it's <b>\\n\"here\"",
            "energy" => 10.5,
            "god-mode" => false,
        }
    }

    fn with_header(header: &str, value: &[u8]) -> Vec<u8> {
        [header.as_bytes(), value].concat()
    }

    #[test]
    fn a_header_names_the_format() {
        let (xml, binary, notation) = (to_xml(&value()), to_binary(&value()), to_notation(&value()).into_bytes());
        for (document, format) in [
            (with_header("<? LLSD/XML ?>\n", &xml), Format::Xml),
            (with_header("<? LLSD/Binary ?>\n", &binary), Format::Binary),
            (with_header("<?llsd/binary?>\r\n", &binary), Format::Binary),
            (with_header("<? llsd/notation ?>\n", &notation), Format::Notation),
            (with_header("<?LLSD/Notation?>", &notation), Format::Notation),
        ] {
            assert_eq!(detect(&document).0, format);
            assert_eq!(deserialize(&document).expect("document"), value());
        }
    }

    #[test]
    fn without_a_header_the_first_character_tells_xml_from_notation() {
        for (document, format) in [
            (to_xml(&value()), Format::Xml),
            (to_serialized_xml(&value()), Format::Xml),
            (with_header("<?xml version=\"1.0\" ?>\n", &to_xml(&value())), Format::Xml),
            (with_header("\u{FEFF}\r\n ", &to_xml(&value())), Format::Xml),
            (to_notation(&value()).into_bytes(), Format::Notation),
            (with_header("\n", to_notation(&value()).as_bytes()), Format::Notation),
        ] {
            assert_eq!(detect(&document).0, format);
            assert_eq!(deserialize(&document).expect("document"), value());
        }
    }

    #[test]
    fn what_is_no_llsd_is_refused() {
        for document in [
            b"".as_slice(),
            b" \n",
            b"<",
            b"<?",
            b"<? LLSD/Binary",
            b"<? LLSD/Binary ?>",
            b"<? llsd/notation ?>\n",
            b"<html><body>Bad gateway</body></html>",
            b"Not found",
            // binary without its header: the Second Life viewer reads it as notation
            b"{\0\0\0\x01k\0\0\0\x01a!}",
        ] {
            assert!(deserialize(document).is_err(), "{:?}", document.escape_ascii().to_string());
        }
    }
}
