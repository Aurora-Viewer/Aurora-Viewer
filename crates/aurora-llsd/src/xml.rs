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

/// Heap allowed per input byte, as the parser counts it: every block it holds
/// at once, spare room and the allocator's share included (see
/// `tests/tree_heap.rs`). An inventory or a login reply takes 9 to 13, a
/// text-heavy file near 1; the densest shapes, short elements each followed by
/// a newline (two nodes for five bytes), up to 96. It was 32 when only the
/// nodes in use were counted, and the heap really held was then up to three
/// times that.
const TREE_BYTES_PER_INPUT_BYTE: usize = 128;
/// Small documents are never refused by the per-byte rule.
const TREE_BYTES_FLOOR: usize = 64 * 1024;
/// Hard cap on the heap one parse holds, whatever the input size. A reply is
/// capped on its way in (see `aurora-net`'s `http_body`), so this stops a
/// document that is small enough to download but expands into a huge tree.
/// An inventory reply takes about 9 times its size, so one at its read limit
/// (64 MiB) takes about 580 MiB, and a COLLADA import, mostly text, about its
/// own size: both stay under it. It was 512 MiB when only the nodes in use
/// were counted, which let the same replies through. The login reply alone
/// may be larger than that and gives its own cap ([`parse_with_max_tree`]).
pub const MAX_TREE_BYTES: usize = 768 * 1024 * 1024;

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
    /// Heap the parse may hold at once.
    budget: usize,
    /// Heap the parse holds now: the tree made so far and its working lists.
    live: usize,
    /// The most `live` has been.
    peak: usize,
    /// The children of the open elements, innermost last. An element's list
    /// is moved out of it into a `Vec` of its exact length once it closes, so
    /// the tree keeps no spare capacity (a list grown by pushes keeps up to
    /// twice its length: four slots for one child).
    pending: Vec<Node>,
    /// The text of the innermost open element. A child is never parsed while
    /// its parent has text pending (the text becomes a node first), so one
    /// buffer serves every level.
    text: Vec<u8>,
}

impl<'a> Parser<'a> {
    fn err(&self, msg: &'static str) -> XmlError {
        XmlError { pos: self.pos, msg }
    }

    fn new(src: &'a [u8], budget: usize) -> Self {
        Parser {
            src,
            pos: 0,
            budget,
            live: 0,
            peak: 0,
            pending: Vec::new(),
            text: Vec::new(),
        }
    }

    /// Count a block of `bytes` before it is allocated.
    fn alloc(&mut self, bytes: usize) -> Result<(), XmlError> {
        let live = self.live.saturating_add(heap(bytes));
        if live > self.budget {
            return Err(self.err(TOO_LARGE));
        }
        self.live = live;
        self.peak = self.peak.max(live);
        Ok(())
    }

    /// Count a block of `bytes` as given back.
    fn free(&mut self, bytes: usize) {
        self.live = self.live.saturating_sub(heap(bytes));
    }

    /// Room for one more pending child. The list grows by doubling, and the
    /// new block is counted before the old one is given back: both are held
    /// while it is copied.
    fn reserve_child(&mut self) -> Result<(), XmlError> {
        let cap = self.pending.capacity();
        if self.pending.len() == cap {
            let grown = (cap * 2).max(16);
            self.alloc(grown * NODE_COST)?;
            self.pending.reserve_exact(grown - self.pending.len());
            self.free(cap * NODE_COST);
        }
        Ok(())
    }

    fn push_child(&mut self, node: Node) {
        debug_assert!(self.pending.len() < self.pending.capacity(), "reserve_child first");
        self.pending.push(node);
    }

    /// Room for `more` bytes of text, grown as [`Parser::reserve_child`].
    fn reserve_text(&mut self, more: usize) -> Result<(), XmlError> {
        let cap = self.text.capacity();
        let needed = self.text.len().saturating_add(more);
        if needed > cap {
            let grown = needed.max(cap * 2).max(64);
            self.alloc(grown)?;
            self.text.reserve_exact(grown - self.text.len());
            self.free(cap);
        }
        Ok(())
    }

    /// An owned copy of `bytes`, counted. Bytes that are not UTF-8 are
    /// replaced (up to three bytes for one), so the copy is made before it is
    /// counted; it is never larger than three times its piece of the input.
    fn string(&mut self, bytes: &[u8]) -> Result<String, XmlError> {
        let s = String::from_utf8_lossy(bytes);
        let size = match &s {
            std::borrow::Cow::Borrowed(b) => b.len(),
            std::borrow::Cow::Owned(o) => o.capacity(),
        };
        self.alloc(size)?;
        Ok(s.into_owned())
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
        let name = self.name_bytes()?;
        self.string(name)
    }

    fn name_bytes(&mut self) -> Result<&'a [u8], XmlError> {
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
        Ok(&self.src[start..self.pos])
    }

    /// Turn the pending text into a child node.
    fn flush_text(&mut self) -> Result<(), XmlError> {
        if !self.text.is_empty() {
            self.reserve_child()?;
            let text = std::mem::take(&mut self.text);
            let s = self.string(&text);
            self.text = text;
            self.text.clear();
            self.push_child(Node::Text(s?));
        }
        Ok(())
    }

    /// Append decoded or CDATA text to the pending text.
    fn add_text(&mut self, bytes: &[u8]) -> Result<(), XmlError> {
        self.reserve_text(bytes.len())?;
        self.text.extend_from_slice(bytes);
        Ok(())
    }

    /// Move the children of the element whose list starts at `start` out of
    /// the pending list, into a list of their exact number.
    fn close(&mut self, start: usize, el: &mut Element) -> Result<(), XmlError> {
        let count = self.pending.len() - start;
        if count > 0 {
            self.alloc(count * NODE_COST)?;
            el.children = self.pending.drain(start..).collect();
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
        // the element's slot in its parent's list is counted with that list
        let name = self.name()?;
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
                    let cap = el.attrs.capacity();
                    if el.attrs.len() == cap {
                        // grown as the pending children, but kept: few elements have many
                        let grown = (cap * 2).max(4);
                        self.alloc(grown * ATTR_COST)?;
                        el.attrs.reserve_exact(grown - el.attrs.len());
                        self.free(cap * ATTR_COST);
                    }
                    // (the decoded copy is never longer than the raw bytes,
                    // nor than three times them with replacement characters)
                    let v = unescape(raw);
                    self.alloc(v.capacity())?;
                    el.attrs.push((k, v));
                }
                None => return Err(self.err("eof in tag")),
            }
        }
        // content
        let start = self.pending.len();
        loop {
            if self.pos >= self.src.len() {
                return Err(self.err("eof in element content"));
            }
            if self.starts_with(b"</") {
                self.flush_text()?;
                self.pos += 2;
                // (compared where it lies, not copied)
                let end = self.name_bytes()?;
                if String::from_utf8_lossy(end) != el.name {
                    return Err(self.err("mismatched end tag"));
                }
                self.skip_ws();
                if self.peek() != Some(b'>') {
                    return Err(self.err("expected '>'"));
                }
                self.pos += 1;
                self.close(start, &mut el)?;
                return Ok(el);
            } else if self.starts_with(b"<![CDATA[") {
                self.pos += 9;
                let from = self.pos;
                self.skip_until(b"]]>")?;
                let src = self.src;
                self.add_text(&src[from..self.pos - 3])?;
            } else if self.starts_with(b"<!--") {
                self.skip_until(b"-->")?;
            } else if self.starts_with(b"<?") {
                self.skip_until(b"?>")?;
            } else if self.peek() == Some(b'<') {
                self.flush_text()?;
                let child = self.element(depth + 1)?;
                self.reserve_child()?;
                self.push_child(Node::Element(child));
            } else {
                let from = self.pos;
                while self.peek().is_some_and(|c| c != b'<') {
                    self.pos += 1;
                }
                // (a short-lived copy, freed before the next is made)
                let decoded = unescape(&self.src[from..self.pos]);
                self.add_text(decoded.as_bytes())?;
            }
        }
    }
}

/// Inline size of one node in its parent's child list.
const NODE_COST: usize = size_of::<Node>();
/// One attribute pair in its element's list, before the bytes of its strings.
const ATTR_COST: usize = size_of::<(String, String)>();
/// The allocator's granule: a block and its header (half a granule) are
/// rounded up to it, and no block is smaller than two (glibc's chunks; the
/// Windows heap and mimalloc, the viewer's, take less).
const ALLOC_GRANULE: usize = 2 * size_of::<usize>();

/// What a block of `bytes` takes from the allocator.
fn heap(bytes: usize) -> usize {
    if bytes == 0 {
        0
    } else {
        bytes
            .saturating_add(ALLOC_GRANULE / 2)
            .next_multiple_of(ALLOC_GRANULE)
            .max(2 * ALLOC_GRANULE)
    }
}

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

/// Heap a parse may hold for an input of `len` bytes, at most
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
    run(Parser::new(src, tree_budget(src.len(), max_tree_bytes))).map(|(root, _)| root)
}

/// The most heap [`parse`] holds at once for `src`, as its budget counts it
/// (the tree, its working lists and the allocator's share of each block),
/// whatever the budget. The callers' limits are checked against it.
pub fn tree_cost(src: &[u8]) -> Result<usize, XmlError> {
    run(Parser::new(src, usize::MAX)).map(|(_, peak)| peak)
}

fn run(mut p: Parser) -> Result<(Element, usize), XmlError> {
    // Skip UTF-8 BOM
    if p.starts_with(&[0xEF, 0xBB, 0xBF]) {
        p.pos = 3;
    }
    p.skip_misc()?;
    let root = p.element(0)?;
    Ok((root, p.peak))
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
        assert_eq!(tree_budget(1000, MAX_TREE_BYTES), TREE_BYTES_FLOOR + 128_000);
        assert_eq!(tree_budget(MAX_TREE_BYTES, MAX_TREE_BYTES), MAX_TREE_BYTES);
        assert_eq!(tree_budget(usize::MAX, MAX_TREE_BYTES), MAX_TREE_BYTES);
        // a larger cap of the caller's lifts the cap only, not the per-byte rule
        assert_eq!(tree_budget(1000, 4 * MAX_TREE_BYTES), TREE_BYTES_FLOOR + 128_000);
        assert_eq!(tree_budget(MAX_TREE_BYTES, 4 * MAX_TREE_BYTES), 4 * MAX_TREE_BYTES);
    }

    #[test]
    fn the_caller_s_cap_refuses_what_is_over_it_and_takes_what_is_under() {
        let mut doc = b"<r>".to_vec();
        for _ in 0..10_000 {
            doc.extend_from_slice(b"<a/>");
        }
        doc.extend_from_slice(b"</r>");
        let cost = tree_cost(&doc).expect("a document");
        assert_eq!(parse_with_max_tree(&doc, cost).expect("at its cap").elements().count(), 10_000);
        assert_eq!(parse_with_max_tree(&doc, cost - 1).unwrap_err().msg, TOO_LARGE);
        assert!(parse(&doc).is_ok());
    }

    #[test]
    fn a_tree_larger_than_its_budget_is_refused() {
        let src = b"<a>t<b x='1'/></a>";
        // the strings a, t, b, x and 1; the text buffer; the pending list;
        // b's list of attributes; a's list of its two children
        let cost = 5 * heap(1) + heap(64) + heap(16 * NODE_COST) + heap(4 * ATTR_COST) + heap(2 * NODE_COST);
        assert_eq!(tree_cost(src), Ok(cost));
        let mut p = Parser::new(src, cost);
        assert!(p.element(0).is_ok());
        assert_eq!(p.peak, cost);
        for short in 1..=cost {
            let mut p = Parser::new(src, cost - short);
            assert_eq!(p.element(0).unwrap_err().msg, TOO_LARGE);
        }
    }

    #[test]
    fn a_closed_element_keeps_no_spare_room() {
        let root = parse(b"<r><a>x</a><b/><c>1<d/>2</c></r>").expect("a document");
        assert_eq!(root.children.capacity(), 3);
        let a = root.child("a").expect("a");
        assert_eq!(a.children.capacity(), 1);
        assert_eq!(root.child("b").expect("b").children.capacity(), 0);
        assert_eq!(root.child("c").expect("c").children.capacity(), 3);
    }

    #[test]
    fn a_block_is_counted_with_the_allocator_s_share() {
        assert_eq!(heap(0), 0);
        // no block under two granules (32 bytes on 64-bit)
        assert_eq!(heap(1), 2 * ALLOC_GRANULE);
        assert_eq!(heap(ALLOC_GRANULE), 2 * ALLOC_GRANULE);
        // the header takes half a granule: 36 bytes take 48 on 64-bit
        assert_eq!(heap(ALLOC_GRANULE * 3 / 2), 2 * ALLOC_GRANULE);
        assert_eq!(heap(ALLOC_GRANULE * 3 / 2 + 1), 3 * ALLOC_GRANULE);
    }
}
