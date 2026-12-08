//! Minimal, allocation-light XML reader used for LLSD+XML and XML-RPC.
//!
//! Supports elements, attributes, text, CDATA, comments, processing
//! instructions, DOCTYPE skipping and the predefined/numeric entities.
//! It is intentionally strict about structure but tolerant about whitespace.

use std::fmt;

/// Deepest element nesting accepted. The parser, the LLSD conversion and the
/// drop of the tree recurse once per level; real LLSD and XML-RPC replies are
/// a few dozen levels deep at most (an inventory skeleton is about ten).
const MAX_DEPTH: usize = 256;

/// Estimated heap allowed per input byte. The tree of a real document stays
/// under 20 (a pretty-printed `<undef />` line is the worst case: an element
/// plus a whitespace text node for 9 bytes); text-heavy files are near 1.
const TREE_BYTES_PER_INPUT_BYTE: usize = 32;
/// Small documents are never refused by the per-byte rule.
const TREE_BYTES_FLOOR: usize = 64 * 1024;
/// Hard cap on the estimated heap of one parsed tree, whatever the input size.
/// A reply is capped on its way in (see `aurora-net`'s `http_body`), so this
/// stops a document that is small enough to download but expands into a huge
/// tree. A large inventory reply (tens of MiB of XML) builds a tree of about
/// ten times its size, and a COLLADA import, mostly text, about its own size:
/// both stay under it. The login reply alone may be larger than that and
/// gives its own cap ([`parse_with_max_tree`]).
pub const MAX_TREE_BYTES: usize = 512 * 1024 * 1024;

/// The message of the error that refuses a tree over its budget, so that a
/// caller can tell it from a malformed document.
pub const TOO_LARGE: &str = "document too large";

/// Longest entity name or character reference between `&` and `;` that
/// [`unescape`] decodes: `#x10FFFF` is 8 bytes, the rest is room for the
/// leading zeros XML allows. A `;` farther away is not part of an entity, so
/// the search never runs past this window and a run of `&` stays linear.
const MAX_ENTITY_LEN: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlError {
    pub pos: usize,
    pub msg: &'static str,
}

impl fmt::Display for XmlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "XML error at byte {}: {}", self.pos, self.msg)
    }
}

impl std::error::Error for XmlError {}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Element(Element),
    Text(String),
}

impl Element {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    /// Iterate child elements, skipping text nodes.
    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|n| match n {
            Node::Element(e) => Some(e),
            Node::Text(_) => None,
        })
    }

    pub fn child(&self, name: &str) -> Option<&Element> {
        self.elements().find(|e| e.name == name)
    }

    /// Concatenated text content of direct text children.
    pub fn text(&self) -> String {
        let mut s = String::new();
        for n in &self.children {
            if let Node::Text(t) = n {
                s.push_str(t);
            }
        }
        s
    }
}

struct Parser<'a> {
    src: &'a [u8],
    pos: usize,
    /// Estimated heap the tree may still take, charged before each node.
    left: usize,
}

impl<'a> Parser<'a> {
    fn err(&self, msg: &'static str) -> XmlError {
        XmlError { pos: self.pos, msg }
    }

    fn charge(&mut self, bytes: usize) -> Result<(), XmlError> {
        match self.left.checked_sub(bytes) {
            Some(left) => {
                self.left = left;
                Ok(())
            }
            None => Err(self.err(TOO_LARGE)),
        }
    }

    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    fn starts_with(&self, s: &[u8]) -> bool {
        self.src[self.pos..].starts_with(s)
    }

    fn skip_ws(&mut self) {
        while let Some(c) = self.peek() {
            if c.is_ascii_whitespace() {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn skip_until(&mut self, pat: &[u8]) -> Result<(), XmlError> {
        while self.pos < self.src.len() {
            if self.starts_with(pat) {
                self.pos += pat.len();
                return Ok(());
            }
            self.pos += 1;
        }
        Err(self.err("unterminated construct"))
    }

    /// Skip prolog items: declarations, comments, PIs, doctype, whitespace.
    fn skip_misc(&mut self) -> Result<(), XmlError> {
        loop {
            self.skip_ws();
            if self.starts_with(b"<?") {
                self.skip_until(b"?>")?;
            } else if self.starts_with(b"<!--") {
                self.skip_until(b"-->")?;
            } else if self.starts_with(b"<!DOCTYPE") || self.starts_with(b"<!doctype") {
                // Handle optional internal subset.
                let mut depth = 0i32;
                while let Some(c) = self.peek() {
                    self.pos += 1;
                    match c {
                        b'[' => depth += 1,
                        b']' => depth -= 1,
                        b'>' if depth <= 0 => break,
                        _ => {}
                    }
                }
            } else {
                return Ok(());
            }
        }
    }

    fn name(&mut self) -> Result<String, XmlError> {
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c.is_ascii_whitespace() || c == b'>' || c == b'/' || c == b'=' {
                break;
            }
            self.pos += 1;
        }
        if start == self.pos {
            return Err(self.err("expected name"));
        }
        Ok(String::from_utf8_lossy(&self.src[start..self.pos]).into_owned())
    }

    /// Turn the pending text into a child node, charged before it is copied.
    fn flush_text(&mut self, text: &mut Vec<u8>, el: &mut Element) -> Result<(), XmlError> {
        if !text.is_empty() {
            self.charge(NODE_COST + text.len())?;
            let s = String::from_utf8_lossy(text).into_owned();
            el.children.push(Node::Text(s));
            text.clear();
        }
        Ok(())
    }

    fn element(&mut self, depth: usize) -> Result<Element, XmlError> {
        if depth > MAX_DEPTH {
            return Err(self.err("nesting too deep"));
        }
        if self.peek() != Some(b'<') {
            return Err(self.err("expected '<'"));
        }
        self.pos += 1;
        let name = self.name()?;
        self.charge(NODE_COST + name.len())?;
        let mut el = Element {
            name,
            ..Default::default()
        };
        // attributes
        loop {
            self.skip_ws();
            match self.peek() {
                Some(b'/') => {
                    self.pos += 1;
                    if self.peek() != Some(b'>') {
                        return Err(self.err("expected '>' after '/'"));
                    }
                    self.pos += 1;
                    return Ok(el);
                }
                Some(b'>') => {
                    self.pos += 1;
                    break;
                }
                Some(_) => {
                    let k = self.name()?;
                    self.skip_ws();
                    if self.peek() != Some(b'=') {
                        return Err(self.err("expected '='"));
                    }
                    self.pos += 1;
                    self.skip_ws();
                    let q = self.peek().ok_or_else(|| self.err("eof in attribute"))?;
                    if q != b'"' && q != b'\'' {
                        return Err(self.err("expected quote"));
                    }
                    self.pos += 1;
                    let start = self.pos;
                    while self.peek().is_some_and(|c| c != q) {
                        self.pos += 1;
                    }
                    if self.peek().is_none() {
                        return Err(self.err("eof in attribute value"));
                    }
                    let raw = &self.src[start..self.pos];
                    self.pos += 1;
                    self.charge(ATTR_COST + k.len() + raw.len())?;
                    el.attrs.push((k, unescape(raw)));
                }
                None => return Err(self.err("eof in tag")),
            }
        }
        // content
        let mut text = Vec::new();
        loop {
            if self.pos >= self.src.len() {
                return Err(self.err("eof in element content"));
            }
            if self.starts_with(b"</") {
                self.flush_text(&mut text, &mut el)?;
                self.pos += 2;
                let end = self.name()?;
                if end != el.name {
                    return Err(self.err("mismatched end tag"));
                }
                self.skip_ws();
                if self.peek() != Some(b'>') {
                    return Err(self.err("expected '>'"));
                }
                self.pos += 1;
                return Ok(el);
            } else if self.starts_with(b"<![CDATA[") {
                self.pos += 9;
                let start = self.pos;
                self.skip_until(b"]]>")?;
                text.extend_from_slice(&self.src[start..self.pos - 3]);
            } else if self.starts_with(b"<!--") {
                self.skip_until(b"-->")?;
            } else if self.starts_with(b"<?") {
                self.skip_until(b"?>")?;
            } else if self.peek() == Some(b'<') {
                self.flush_text(&mut text, &mut el)?;
                let child = self.element(depth + 1)?;
                el.children.push(Node::Element(child));
            } else {
                let start = self.pos;
                while self.peek().is_some_and(|c| c != b'<') {
                    self.pos += 1;
                }
                let decoded = unescape(&self.src[start..self.pos]);
                text.extend_from_slice(decoded.as_bytes());
            }
        }
    }
}

/// Inline size of one node in its parent's child list.
const NODE_COST: usize = size_of::<Node>();
/// One attribute pair, before the bytes of its strings.
const ATTR_COST: usize = 2 * size_of::<String>();

/// Decode XML entities in raw text.
pub fn unescape(raw: &[u8]) -> String {
    if !raw.contains(&b'&') {
        return String::from_utf8_lossy(raw).into_owned();
    }
    let mut out: Vec<u8> = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'&' {
            // Look for the `;` only within the longest entity, so that an `&`
            // with no entity after it costs a few bytes, not the rest of the input.
            let after = &raw[i + 1..];
            let window = &after[..after.len().min(MAX_ENTITY_LEN + 1)];
            if let Some(len) = window.iter().position(|&c| c == b';')
                && let Some(c) = entity(&after[..len])
            {
                let mut buf = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                i += len + 2;
                continue;
            }
        }
        out.push(raw[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The character an entity name (the bytes between `&` and `;`) stands for.
fn entity(ent: &[u8]) -> Option<char> {
    match ent {
        b"amp" => Some('&'),
        b"lt" => Some('<'),
        b"gt" => Some('>'),
        b"quot" => Some('"'),
        b"apos" => Some('\''),
        _ if ent.first() == Some(&b'#') => {
            let s = std::str::from_utf8(&ent[1..]).unwrap_or("");
            let v = if let Some(h) = s.strip_prefix('x').or_else(|| s.strip_prefix('X')) {
                u32::from_str_radix(h, 16).ok()
            } else {
                s.parse::<u32>().ok()
            };
            v.and_then(char::from_u32)
        }
        _ => None,
    }
}

/// Escape text for inclusion in XML content or attribute values.
pub fn escape(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
}

/// Estimated heap a tree may take for an input of `len` bytes, at most
/// `max_tree_bytes`.
fn tree_budget(len: usize, max_tree_bytes: usize) -> usize {
    len.saturating_mul(TREE_BYTES_PER_INPUT_BYTE)
        .saturating_add(TREE_BYTES_FLOOR)
        .min(max_tree_bytes)
}

/// Parse a complete XML document and return its root element. A document
/// nested deeper than [`MAX_DEPTH`] or whose tree would take more than its
/// budget (per input byte, and the hard cap [`MAX_TREE_BYTES`]) is refused
/// with [`TOO_LARGE`].
pub fn parse(src: &[u8]) -> Result<Element, XmlError> {
    parse_with_max_tree(src, MAX_TREE_BYTES)
}

/// [`parse`] with another hard cap on the tree, for a reply that is allowed
/// to be larger than every other one (the login reply, which carries the
/// whole inventory skeleton). The per-byte budget still applies.
pub fn parse_with_max_tree(src: &[u8], max_tree_bytes: usize) -> Result<Element, XmlError> {
    let mut p = Parser {
        src,
        pos: 0,
        left: tree_budget(src.len(), max_tree_bytes),
    };
    // Skip UTF-8 BOM
    if p.starts_with(&[0xEF, 0xBB, 0xBF]) {
        p.pos = 3;
    }
    p.skip_misc()?;
    p.element(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_simple_doc() {
        let doc = br#"<?xml version="1.0"?><!-- c --><a x="1 &amp; 2"><b>t&lt;x&#65;</b><c/><![CDATA[<raw>]]></a>"#;
        let e = parse(doc).unwrap();
        assert_eq!(e.name, "a");
        assert_eq!(e.attr("x"), Some("1 & 2"));
        assert_eq!(e.child("b").unwrap().text(), "t<xA");
        assert!(e.child("c").unwrap().children.is_empty());
        assert_eq!(e.text(), "<raw>");
    }

    #[test]
    fn rejects_mismatch() {
        assert!(parse(b"<a><b></a>").is_err());
        assert!(parse(b"<a>").is_err());
    }

    #[test]
    fn entities_and_character_references_decode() {
        assert_eq!(unescape(b"&amp;&lt;&gt;&quot;&apos;"), "&<>\"'");
        assert_eq!(unescape(b"&#65;&#x42;&#X43;&#x10FFFF;"), "ABC\u{10FFFF}");
        // leading zeros fit in the window
        assert_eq!(unescape(b"&#x0000041;"), "A");
        assert_eq!(unescape(b"a&b &amp; c&;d"), "a&b & c&;d");
        // not a character, not an entity: left as written
        assert_eq!(unescape(b"&#xD800;&unknown;&#;"), "&#xD800;&unknown;&#;");
    }

    #[test]
    fn an_ampersand_with_a_far_semicolon_stays_literal() {
        let mut raw = b"&".to_vec();
        raw.extend(std::iter::repeat_n(b'x', MAX_ENTITY_LEN + 1));
        raw.push(b';');
        assert_eq!(unescape(&raw).as_bytes(), raw.as_slice());
        // the same name one byte shorter is inside the window: still not an
        // entity, still literal
        let mut raw = b"&".to_vec();
        raw.extend(std::iter::repeat_n(b'x', MAX_ENTITY_LEN));
        raw.push(b';');
        assert_eq!(unescape(&raw).as_bytes(), raw.as_slice());
        // a real entity after a run of ampersands is still decoded
        assert_eq!(unescape(b"&&&&amp;"), "&&&&");
    }

    #[test]
    fn many_ampersands_without_a_semicolon_stay_linear() {
        // Quadratic, this is about 5e11 comparisons: minutes. Linear, a few ms.
        let raw = vec![b'&'; 8 << 20];
        let started = std::time::Instant::now();
        let out = unescape(&raw);
        assert_eq!(out.len(), raw.len());
        // and through the parser, in text and in an attribute
        let mut doc = b"<a x=\"".to_vec();
        doc.extend_from_slice(&raw[..1 << 20]);
        doc.extend_from_slice(b"\">");
        doc.extend_from_slice(&raw[..1 << 20]);
        doc.extend_from_slice(b";</a>");
        let el = parse(&doc).unwrap();
        assert_eq!(el.attr("x").map(str::len), Some(1 << 20));
        assert_eq!(el.text().len(), (1 << 20) + 1);
        assert!(started.elapsed() < std::time::Duration::from_secs(20), "unescape is not linear");
    }

    fn nested(depth: usize) -> Vec<u8> {
        let mut doc = Vec::new();
        for _ in 0..depth {
            doc.extend_from_slice(b"<a>");
        }
        for _ in 0..depth {
            doc.extend_from_slice(b"</a>");
        }
        doc
    }

    #[test]
    fn nesting_is_bounded_without_overflowing_the_stack() {
        assert!(parse(&nested(MAX_DEPTH + 1)).is_ok());
        let err = parse(&nested(MAX_DEPTH + 2)).unwrap_err();
        assert_eq!(err.msg, "nesting too deep");
        // far deeper than any stack could take: refused at the limit
        let opening = b"<a>".repeat(1_000_000);
        assert_eq!(parse(&opening).unwrap_err().msg, "nesting too deep");
    }

    #[test]
    fn real_shaped_documents_fit_the_budget() {
        // 100 000 empty elements with a newline each
        let mut doc = b"<r>".to_vec();
        for _ in 0..100_000 {
            doc.extend_from_slice(
                b"<a/>
",
            );
        }
        doc.extend_from_slice(b"</r>");
        assert_eq!(parse(&doc).unwrap().elements().count(), 100_000);

        // the worst real shape: one `<undef />` and its whitespace per line
        let mut doc = b"<r>
"
        .to_vec();
        for _ in 0..100_000 {
            doc.extend_from_slice(
                b"<undef />
",
            );
        }
        doc.extend_from_slice(b"</r>");
        assert_eq!(parse(&doc).unwrap().elements().count(), 100_000);

        // a flood of attributes
        let mut doc = b"<r><a".to_vec();
        for i in 0..100_000u32 {
            doc.extend_from_slice(format!(" k{i}=''").as_bytes());
        }
        doc.extend_from_slice(b"/></r>");
        assert_eq!(parse(&doc).unwrap().child("a").unwrap().attrs.len(), 100_000);
    }

    #[test]
    fn the_budget_grows_with_the_input_up_to_the_cap() {
        assert_eq!(tree_budget(0, MAX_TREE_BYTES), TREE_BYTES_FLOOR);
        assert_eq!(tree_budget(1000, MAX_TREE_BYTES), TREE_BYTES_FLOOR + 32_000);
        assert_eq!(tree_budget(MAX_TREE_BYTES, MAX_TREE_BYTES), MAX_TREE_BYTES);
        assert_eq!(tree_budget(usize::MAX, MAX_TREE_BYTES), MAX_TREE_BYTES);
        // a larger cap of the caller's lifts the cap only, not the per-byte rule
        assert_eq!(tree_budget(1000, 4 * MAX_TREE_BYTES), TREE_BYTES_FLOOR + 32_000);
        assert_eq!(tree_budget(MAX_TREE_BYTES, 4 * MAX_TREE_BYTES), 4 * MAX_TREE_BYTES);
    }

    #[test]
    fn the_caller_s_cap_refuses_what_is_over_it_and_takes_what_is_under() {
        let mut doc = b"<r>".to_vec();
        for _ in 0..10_000 {
            doc.extend_from_slice(b"<a/>");
        }
        doc.extend_from_slice(b"</r>");
        // the root and 10 000 children of one-byte names
        let cost = 10_001 * (NODE_COST + 1);
        assert_eq!(parse_with_max_tree(&doc, cost).expect("at its cap").elements().count(), 10_000);
        assert_eq!(parse_with_max_tree(&doc, cost - 1).unwrap_err().msg, TOO_LARGE);
        assert!(parse(&doc).is_ok());
    }

    #[test]
    fn a_tree_larger_than_its_budget_is_refused() {
        let src = b"<a>t<b x='1'/></a>";
        // element a, its text, element b with one attribute
        let cost = (NODE_COST + 1) + (NODE_COST + 1) + (NODE_COST + 1) + (ATTR_COST + 1 + 1);
        let mut p = Parser { src, pos: 0, left: cost };
        assert!(p.element(0).is_ok());
        assert_eq!(p.left, 0);
        for short in 1..=cost {
            let mut p = Parser {
                src,
                pos: 0,
                left: cost - short,
            };
            assert_eq!(p.element(0).unwrap_err().msg, TOO_LARGE);
        }
    }

    #[test]
    fn the_floor_is_spent_node_by_node() {
        let mut p = Parser {
            src: b"",
            pos: 0,
            left: tree_budget(0, MAX_TREE_BYTES),
        };
        let one = NODE_COST + 1;
        assert!(p.charge((TREE_BYTES_FLOOR / one) * one).is_ok());
        assert_eq!(p.charge(one).unwrap_err().msg, TOO_LARGE);
        // the densest element a document can ask for (`<a/>`, 4 bytes) costs
        // less than the 32 bytes per input byte it brings with it
        const { assert!(NODE_COST + 1 < 4 * TREE_BYTES_PER_INPUT_BYTE) };
    }
}
