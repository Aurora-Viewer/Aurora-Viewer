//! The caret's path through a script: the enclosing block headers for
//! LSL, the enclosing top-level function for SLua. Pure text analysis,
//! kept apart from the editor so it can be tested without a frame; the
//! editor caches one [`Cache`] per shown text and asks it for the path
//! of the caret line.

use std::ops::Range;

/// One step of the path: a header (or a function name) and the 0-based
/// line it starts on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Step {
    pub(super) text: String,
    pub(super) line: usize,
}

/// An LSL `{ … }` block: its header, the line the header starts on, and
/// the char positions of its braces (`close` is the text length when the
/// block was never closed).
#[derive(Clone, Debug)]
struct Block {
    text: String,
    line: usize,
    open: usize,
    close: usize,
}

/// A top-level SLua function and the lines it spans, both included.
#[derive(Clone, Debug)]
struct LuaFunction {
    name: String,
    start_line: usize,
    end_line: usize,
    /// Char span of the declaration: the `function` keyword to just
    /// past its matching `end` (the text end while unclosed).
    start_at: usize,
    end_at: usize,
}

/// Everything the path of a text needs, built once and rebuilt only
/// when the shown text, its view (source or preprocessed) or its
/// language changes. The freshness key is a hash of the text plus its
/// length, so checking it each frame does not compare every character.
pub(super) struct Cache {
    source: String,
    stamp: u64,
    processed: bool,
    lua: bool,
    chars: Vec<char>,
    /// Per character: belongs to a code token (a word, a number, or
    /// punctuation), as opposed to whitespace, a comment, a string or
    /// a directive.
    code: Vec<bool>,
    /// Per character: inside a string literal. Not code (its braces
    /// open nothing), but kept in header text, unlike comments.
    strings: Vec<bool>,
    /// Char index at which each line starts, in `position` numbering:
    /// line 0 at 0, each line after a `\n`.
    line_starts: Vec<usize>,
    blocks: Vec<Block>,
    functions: Vec<LuaFunction>,
    /// The lexing the masks were built from, so a refresh can tell
    /// whether the suffix tokenization still matches the cache's.
    lexed: std::sync::Arc<[super::syntax::Lexed]>,
}

/// FNV-1a over the text bytes: deterministic across calls, unlike the
/// standard hasher's random keys.
/// The shared byte prefix of `a` and `b`, by chunked compares.
fn common_prefix(a: &[u8], b: &[u8]) -> usize {
    let mut n = 0;
    while n + 32 <= a.len().min(b.len()) && a[n..n + 32] == b[n..n + 32] {
        n += 32;
    }
    n + a[n..].iter().zip(&b[n..]).take_while(|(x, y)| x == y).count()
}

/// The shared byte suffix of `a` and `b`, at most `within` bytes.
fn common_suffix(a: &[u8], b: &[u8], within: usize) -> usize {
    let mut n = 0;
    while n + 32 <= within && a[a.len() - n - 32..a.len() - n] == b[b.len() - n - 32..b.len() - n] {
        n += 32;
    }
    while n < within && a[a.len() - 1 - n] == b[b.len() - 1 - n] {
        n += 1;
    }
    n
}

fn stamp_of(source: &str) -> u64 {
    // FNV-1a over 8-byte chunks (the stamp is only ever compared for
    // equality with itself): the per-byte form cost ~0.4 ms a frame
    // on a half-megabyte script just to answer "unchanged?".
    let bytes = source.as_bytes();
    let mut hash = 0xcbf2_9ce4_8482_2325u64;
    let (chunks, remainder) = bytes.as_chunks::<8>();
    for chunk in chunks {
        hash ^= u64::from_le_bytes(*chunk);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    for byte in remainder {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash ^ (bytes.len() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

/// Fill the code/string masks for `source` from its lexing.
fn fill_masks(source: &str, lexed: &[super::syntax::Lexed], code: &mut [bool], strings: &mut [bool]) {
    let mut at = 0usize;
    for token in lexed {
        let text = &source[token.bytes.clone()];
        let token_code = match token.kind {
            super::syntax::Lex::Word | super::syntax::Lex::Punct => true,
            // A number is an atom of digits; a string is an atom of
            // quotes. Only the number's characters are code.
            super::syntax::Lex::Atom => text.chars().next().is_some_and(|c| c.is_ascii_digit() || c == '.'),
            super::syntax::Lex::Space | super::syntax::Lex::Comment | super::syntax::Lex::Directive => false,
        };
        let token_string = token.kind == super::syntax::Lex::Atom && text.starts_with('"');
        let count = text.chars().count();
        for (slot, string_slot) in code.iter_mut().skip(at).take(count).zip(strings.iter_mut().skip(at).take(count)) {
            *slot = token_code;
            *string_slot = token_string;
        }
        at += count;
    }
}

impl Cache {
    #[cfg(test)]
    pub(super) fn build(source: &str, processed: bool, lua: bool) -> Self {
        let lexed = crate::ui::scripts::syntax::lexed(source, lua);
        Self::build_lexed(source, processed, lua, std::sync::Arc::from(lexed))
    }

    /// Build from an already-lexed text (the view's shared token cache),
    /// so an edit is tokenized once, not once per consumer.
    pub(super) fn build_lexed(source: &str, processed: bool, lua: bool, lexed: std::sync::Arc<[super::syntax::Lexed]>) -> Self {
        let chars: Vec<char> = source.chars().collect();
        let mut code = vec![false; chars.len()];
        let mut strings = vec![false; chars.len()];
        fill_masks(source, &lexed, &mut code, &mut strings);
        let mut line_starts = vec![0usize];
        for (index, c) in chars.iter().enumerate() {
            if *c == '\n' {
                line_starts.push(index + 1);
            }
        }
        let mut cache = Cache {
            source: source.to_owned(),
            stamp: stamp_of(source),
            processed,
            lua,
            chars,
            code,
            strings,
            line_starts,
            blocks: Vec::new(),
            functions: Vec::new(),
            lexed: lexed.clone(),
        };
        if lua {
            cache.functions = lua_functions(&cache, &lexed);
        } else {
            cache.blocks = lsl_blocks(&cache);
        }
        cache
    }

    /// Whether this cache already holds `source` in the given view and
    /// language.
    pub(super) fn is_fresh(&self, source: &str, processed: bool, lua: bool) -> bool {
        self.stamp == stamp_of(source) && self.source.len() == source.len() && self.processed == processed && self.lua == lua
    }

    /// Update the cache in place for `source` (same view and
    /// language): splice the char, code, string and line-start
    /// tables at the changed range instead of rebuilding them over
    /// the whole text per keystroke, then re-derive the blocks or
    /// functions from the spliced tables. Returns false when the
    /// view or language changed (the caller builds afresh).
    pub(super) fn refresh(&mut self, source: &str, processed: bool, lua: bool, lexed: &std::sync::Arc<[super::syntax::Lexed]>) -> bool {
        if self.processed != processed || self.lua != lua {
            return false;
        }
        let old_text = std::mem::take(&mut self.source);
        let old_bytes = old_text.as_bytes();
        let new_bytes = source.as_bytes();
        let mut prefix = common_prefix(old_bytes, new_bytes);
        while !source.is_char_boundary(prefix) {
            prefix -= 1;
        }
        // The byte prefix is only reusable up to the first token
        // whose classification changed: changing a lone `/` into
        // `//` reclassifies the first slash too, but it sits in the
        // unchanged bytes and would keep its old punctuation flag,
        // letting a comment's text read as code. Pull the splice
        // start back to that token's start (the block reuse below
        // keys off the same boundary).
        if let Some(at) = self
            .lexed
            .iter()
            .zip(lexed.iter())
            .position(|(old, new)| old.bytes != new.bytes || old.kind != new.kind)
        {
            prefix = prefix.min(self.lexed[at].bytes.start.min(lexed[at].bytes.start));
        }
        let room = old_bytes.len().min(new_bytes.len()) - prefix;
        let mut suffix = common_suffix(old_bytes, new_bytes, room);
        while suffix > 0 && !source.is_char_boundary(source.len() - suffix) {
            suffix -= 1;
        }
        let prefix_chars = old_text[..prefix].chars().count();
        let suffix_chars = old_text[old_text.len() - suffix..].chars().count();
        let old_mid_end_char = self.chars.len() - suffix_chars;
        let new_mid_end_byte = source.len() - suffix;
        let new_mid_end_char = prefix_chars + source[prefix..new_mid_end_byte].chars().count();
        let old_mid_len = old_mid_end_char - prefix_chars;
        let new_mid_len = new_mid_end_char - prefix_chars;
        // The changed range's code/string flags, from the tokens that
        // overlap it (the shared lexing of the new text).
        let mut mid_code = vec![false; new_mid_len];
        let mut mid_strings = vec![false; new_mid_len];
        let mut cur_byte = prefix;
        let mut cur_char = 0usize;
        for token in lexed.iter() {
            if token.bytes.end <= prefix {
                continue;
            }
            if token.bytes.start >= new_mid_end_byte {
                break;
            }
            let tok_start = token.bytes.start.max(prefix);
            if tok_start > cur_byte {
                cur_char += source[cur_byte..tok_start].chars().count();
                cur_byte = tok_start;
            }
            let tok_end = token.bytes.end.min(new_mid_end_byte);
            let text = &source[token.bytes.clone()];
            let token_code = match token.kind {
                super::syntax::Lex::Word | super::syntax::Lex::Punct => true,
                super::syntax::Lex::Atom => text.chars().next().is_some_and(|c| c.is_ascii_digit() || c == '.'),
                super::syntax::Lex::Space | super::syntax::Lex::Comment | super::syntax::Lex::Directive => false,
            };
            let token_string = token.kind == super::syntax::Lex::Atom && text.starts_with('"');
            let count = source[cur_byte..tok_end].chars().count();
            for (slot, string_slot) in mid_code[cur_char..]
                .iter_mut()
                .take(count)
                .zip(mid_strings[cur_char..].iter_mut().take(count))
            {
                *slot = token_code;
                *string_slot = token_string;
            }
            cur_char += count;
            cur_byte = tok_end;
            if tok_end >= new_mid_end_byte {
                break;
            }
        }
        // The spliced suffix flags are only valid while the suffix
        // tokenization is unchanged: inserting `/*` or a quote at
        // the top reclassifies the whole suffix, and the old flags
        // would keep treating its braces as code. A token boundary
        // at the suffix start in both lexings, with matching token
        // counts and first tokens, means the suffix lexed the same.
        let old_suffix_start = old_text.len() - suffix;
        let new_suffix_start = source.len() - suffix;
        let hi_old = self.lexed.partition_point(|tok| tok.bytes.start < old_suffix_start);
        let hi_new = lexed.partition_point(|tok| tok.bytes.start < new_suffix_start);
        let straddles = |tokens: &[super::syntax::Lexed], hi: usize, boundary: usize| hi > 0 && tokens[hi - 1].bytes.end > boundary;
        let trust_suffix = !straddles(&self.lexed, hi_old, old_suffix_start)
            && !straddles(lexed, hi_new, new_suffix_start)
            && self.lexed.len() - hi_old == lexed.len() - hi_new
            && (hi_old >= self.lexed.len()
                || (self.lexed[hi_old].kind == lexed[hi_new].kind
                    && old_text[self.lexed[hi_old].bytes.clone()] == source[lexed[hi_new].bytes.clone()]));
        let middle_chars: Vec<char> = source[prefix..new_mid_end_byte].chars().collect();
        self.chars.splice(prefix_chars..old_mid_end_char, middle_chars);
        self.code.splice(prefix_chars..old_mid_end_char, mid_code);
        self.strings.splice(prefix_chars..old_mid_end_char, mid_strings);
        if !trust_suffix {
            fill_masks(source, lexed, &mut self.code, &mut self.strings);
        }
        self.lexed = lexed.clone();
        let char_delta = new_mid_len as isize - old_mid_len as isize;
        let mut starts: Vec<usize> = self.line_starts.iter().copied().filter(|&s| s <= prefix_chars).collect();
        for (i, c) in self.chars[prefix_chars..new_mid_end_char].iter().enumerate() {
            if *c == '\n' {
                starts.push(prefix_chars + i + 1);
            }
        }
        starts.extend(
            self.line_starts
                .iter()
                .filter(|&&s| s > old_mid_end_char)
                .map(|&s| (s as isize + char_delta) as usize),
        );
        self.line_starts = starts;
        self.source = source.to_owned();
        self.stamp = stamp_of(source);
        if lua {
            let functions = lua_functions(self, lexed);
            self.functions = functions;
            self.blocks = Vec::new();
        } else {
            // Blocks that closed before the edit are final; rescan
            // from the edit with the brace stack rebuilt up to it
            // (Lua keeps the full function scan: its span stack
            // cannot be seeded from the functions list alone).
            let retained: Vec<Block> = self.blocks.iter().filter(|b| b.close < prefix_chars).cloned().collect();
            let blocks = lsl_blocks_from(self, prefix_chars, retained);
            self.blocks = blocks;
            self.functions = Vec::new();
        }
        true
    }

    /// The 0-based line holding char index `at`.
    fn line_of(&self, at: usize) -> usize {
        match self.line_starts.binary_search(&at) {
            Ok(line) => line,
            Err(line) => line.saturating_sub(1),
        }
    }

    /// Path at the actual caret, including a block once its opening brace is passed.
    pub(super) fn path_at(&self, line: usize, column: usize) -> Vec<Step> {
        let start = self.line_starts.get(line).copied().unwrap_or(self.chars.len());
        let end = self.line_starts.get(line + 1).copied().unwrap_or(self.chars.len());
        let caret = start.saturating_add(column).min(end);
        if self.lua {
            return self
                .functions
                .iter()
                .filter(|f| f.start_at <= caret && caret <= f.end_at)
                .map(|f| Step {
                    text: f.name.clone(),
                    line: f.start_line,
                })
                .collect();
        }
        self.blocks
            .iter()
            .filter(|block| block.open < caret && caret <= block.close)
            .map(|block| Step {
                text: block.text.clone(),
                line: block.line,
            })
            .collect()
    }

    /// The path of caret line `caret_line` (0-based): enclosing steps,
    /// outermost first. Test-only: production reads `path_at`.
    #[cfg(test)]
    pub(super) fn path(&self, caret_line: usize) -> Vec<Step> {
        if self.lua {
            return self
                .functions
                .iter()
                .filter(|f| f.start_line <= caret_line && caret_line <= f.end_line)
                .map(|f| Step {
                    text: f.name.clone(),
                    line: f.start_line,
                })
                .collect();
        }
        // The char index where the caret line starts (the text length
        // past the last line). A block belongs to the path when the
        // caret line starts after its `{` and at or before its `}`:
        // the line of the `{` itself is not inside the block yet, the
        // line of the `}` still is.
        let end = self.line_starts.get(caret_line).copied().unwrap_or(self.chars.len());
        self.blocks
            .iter()
            .filter(|block| block.open < end && end <= block.close)
            .map(|block| Step {
                text: block.text.clone(),
                line: block.line,
            })
            .collect()
    }
}

/// The path of `caret_line` in `source`, building the analysis on the
/// spot: for tests and one-off callers.
#[cfg(test)]
pub(super) fn path(source: &str, lua: bool, caret_line: usize) -> Vec<Step> {
    Cache::build(source, false, lua).path(caret_line)
}

/// The header of the block opening at `open`: the text back to just
/// after the last `;`, `{` or `}` code character before it, where a
/// `;` inside parentheses (a `for` header) does not cut it. Returns
/// the header text (non-code characters dropped, whitespace runs
/// collapsed to single spaces, trimmed) and the char index of its
/// first word. A header of nothing but whitespace or dropped text
/// yields no first word and an empty text.
fn block_header(chars: &[char], code: &[bool], strings: &[bool], open: usize) -> (String, Option<usize>) {
    let mut depth = 0i32;
    let mut start = 0usize;
    for index in (0..open).rev() {
        if !code[index] {
            continue;
        }
        match chars[index] {
            ')' => depth += 1,
            '(' => depth = depth.saturating_sub(1),
            ';' if depth == 0 => {
                start = index + 1;
                break;
            }
            '{' | '}' => {
                start = index + 1;
                break;
            }
            _ => {}
        }
    }
    let mut text = String::new();
    let mut first_word = None;
    let mut spaced = false;
    for index in start..open {
        let c = chars[index];
        if (code[index] || strings[index]) && !c.is_whitespace() {
            if first_word.is_none() {
                first_word = Some(index);
            }
            if spaced && !text.is_empty() {
                text.push(' ');
            }
            spaced = false;
            text.push(c);
        } else {
            // Whitespace and dropped non-code runs (comments,
            // directives) both separate the words around them; a
            // string's characters stay, braces inside it aside.
            spaced = true;
        }
    }
    (text, first_word)
}

/// Every LSL block of the text, outermost order (by opening brace),
/// skipping blocks whose header text is empty. A `}` with no open
/// block is ignored; blocks still open at the end run to the end of
/// the text.
fn lsl_blocks(cache: &Cache) -> Vec<Block> {
    lsl_blocks_from(cache, 0, Vec::new())
}

/// [`lsl_blocks`] resuming at char `from`: the brace stack before it
/// is rebuilt by a bare scan (no headers computed), and `retained`
/// blocks (already closed before `from`) are kept as they are.
fn lsl_blocks_from(cache: &Cache, from: usize, mut blocks: Vec<Block>) -> Vec<Block> {
    let mut stack: Vec<usize> = Vec::new();
    let record = |open: usize, close: usize, blocks: &mut Vec<Block>| {
        let (text, first_word) = block_header(&cache.chars, &cache.code, &cache.strings, open);
        if let Some(first) = first_word
            && !text.is_empty()
        {
            blocks.push(Block {
                text,
                line: cache.line_of(first),
                open,
                close,
            });
        }
    };
    let from = from.min(cache.chars.len());
    for index in 0..from {
        if !cache.code[index] {
            continue;
        }
        match cache.chars[index] {
            '{' => stack.push(index),
            '}' => {
                stack.pop();
            }
            _ => {}
        }
    }
    for index in from..cache.chars.len() {
        if !cache.code[index] {
            continue;
        }
        match cache.chars[index] {
            '{' => stack.push(index),
            '}' => {
                if let Some(open) = stack.pop() {
                    record(open, index, &mut blocks);
                }
            }
            _ => {}
        }
    }
    for open in stack {
        record(open, cache.chars.len(), &mut blocks);
    }
    blocks.sort_by_key(|block| block.open);
    blocks
}

/// The name a `function` token at `cp` in the code tokens declares, in
/// any of the spellings a top-level declaration takes:
/// `function name(`, `function M.name(`, `function M:name(` (with
/// `local` before `function`, too), or `local name = function(`.
/// The name is rebuilt from its own tokens, so a comment or stray
/// spaces between them (`M /* note */ .run`) never reach the label.
fn declared_name(source: &str, code: &[(Range<usize>, super::syntax::Lex, Range<usize>)], cp: usize) -> Option<String> {
    let text = |index: usize| source[code[index].2.clone()].to_owned();
    let word = |index: usize| index < code.len() && code[index].1 == super::syntax::Lex::Word;
    let punct = |index: usize, want: &str| index < code.len() && code[index].1 == super::syntax::Lex::Punct && text(index) == want;
    // `function <name>(`: one name token, then any `.name` / `:name`
    // pairs, then the opening parenthesis.
    if word(cp + 1) {
        let mut name = text(cp + 1);
        let mut next = cp + 2;
        while (punct(next, ".") || punct(next, ":")) && word(next + 1) {
            name.push_str(&text(next));
            name.push_str(&text(next + 1));
            next += 2;
        }
        if punct(next, "(") && !name.is_empty() {
            return Some(name);
        }
    }
    // `local <name> = function(`.
    if cp >= 3
        && code[cp - 3].1 == super::syntax::Lex::Word
        && text(cp - 3) == "local"
        && word(cp - 2)
        && punct(cp - 1, "=")
        && punct(cp + 1, "(")
    {
        return Some(text(cp - 2));
    }
    None
}

/// Every top-level SLua function of the text and the lines it spans.
/// The scan walks the whole file once, classifying words with the same
/// rules as block matching (`editing::lua_block_match_tokens` keeps the
/// classification in `editing::lua_if_is_statement`): an if-expression
/// opens no span, and a loop's own `do` rides on its `for`/`while`
/// span, so an `end` pairs with the opener the matcher would pair it
/// with. Only a `function` seen at nesting depth zero and spelled as
/// a declaration ([`declared_name`]) becomes a step; nested and
/// anonymous functions still open spans, so their `end`s nest right.
fn lua_functions(cache: &Cache, lexed: &[super::syntax::Lexed]) -> Vec<LuaFunction> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Span {
        Function,
        Plain,
        If,
        ExprIf,
        ForWhile,
        Repeat,
    }
    #[derive(Clone)]
    struct Open {
        kind: Span,
        do_range: Option<Range<usize>>,
        saw_else: bool,
        /// Index into the result, when this span is a top-level
        /// declaration.
        function: Option<usize>,
    }
    let source = &cache.source;
    let code: Vec<(Range<usize>, super::syntax::Lex, Range<usize>)> = super::editing::lex_chars_from(lexed, source)
        .into_iter()
        .filter(|(_, kind, _)| {
            !matches!(
                kind,
                super::syntax::Lex::Space | super::syntax::Lex::Comment | super::syntax::Lex::Directive
            )
        })
        .collect();
    let text = |tok: &(Range<usize>, super::syntax::Lex, Range<usize>)| source[tok.2.clone()].to_owned();
    let mut functions: Vec<LuaFunction> = Vec::new();
    let mut open: Vec<Open> = Vec::new();
    for (cp, tok) in code.iter().enumerate() {
        if tok.1 != super::syntax::Lex::Word {
            continue;
        }
        let range = tok.0.clone();
        match text(tok).as_str() {
            "function" => {
                // An if-expression has no `end` of its own, so its span
                // stays on the stack past the expression: it must not
                // make the next top-level function look nested.
                let top_level = open.iter().all(|o| o.kind == Span::ExprIf);
                let function = if top_level {
                    declared_name(source, &code, cp).map(|name| {
                        functions.push(LuaFunction {
                            name,
                            start_line: cache.line_of(range.start),
                            end_line: cache.line_of(cache.chars.len()),
                            start_at: range.start,
                            end_at: cache.chars.len(),
                        });
                        functions.len() - 1
                    })
                } else {
                    None
                };
                open.push(Open {
                    kind: Span::Function,
                    do_range: None,
                    saw_else: false,
                    function,
                });
            }
            "if" => {
                let prev = cp.checked_sub(1).map(|prev| (code[prev].1, text(&code[prev])));
                let enclosing_expr = open.last().is_some_and(|o| o.kind == Span::ExprIf);
                let kind = if super::editing::lua_if_is_statement(prev.as_ref().map(|(k, t)| (*k, t.as_str())), enclosing_expr) {
                    Span::If
                } else {
                    Span::ExprIf
                };
                open.push(Open {
                    kind,
                    do_range: None,
                    saw_else: false,
                    function: None,
                });
            }
            "for" | "while" => open.push(Open {
                kind: Span::ForWhile,
                do_range: None,
                saw_else: false,
                function: None,
            }),
            "do" => {
                // A completed if-expression in the loop header
                // (`while (if c then a else b) do`) is still on the
                // stack at its `do`: close those frames first so the
                // `do` pairs with the loop, not a spurious block.
                while open.last().is_some_and(|o| o.kind == Span::ExprIf) {
                    open.pop();
                }
                if open.last().is_some_and(|o| o.kind == Span::ForWhile && o.do_range.is_none()) {
                    open.last_mut().expect("loop open").do_range = Some(range);
                } else {
                    open.push(Open {
                        kind: Span::Plain,
                        do_range: None,
                        saw_else: false,
                        function: None,
                    });
                }
            }
            "repeat" => open.push(Open {
                kind: Span::Repeat,
                do_range: None,
                saw_else: false,
                function: None,
            }),
            "else" | "elseif" => {
                while open.last().is_some_and(|o| o.kind == Span::ExprIf && o.saw_else) {
                    open.pop();
                }
                if text(tok) == "else"
                    && let Some(top) = open.last_mut()
                    && top.kind == Span::ExprIf
                {
                    top.saw_else = true;
                }
            }
            "end" | "until" => {
                let repeat = text(tok) == "until";
                let found = open.iter().rposition(|o| {
                    if repeat {
                        o.kind == Span::Repeat
                    } else {
                        o.kind != Span::Repeat && o.kind != Span::ExprIf
                    }
                });
                if let Some(pos) = found {
                    let opened = open[pos].clone();
                    open.truncate(pos);
                    if let Some(index) = opened.function {
                        functions[index].end_line = cache.line_of(range.start);
                        functions[index].end_at = range.end;
                    }
                }
            }
            _ => {}
        }
    }
    functions
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steps(source: &str, lua: bool, caret_line: usize) -> Vec<(String, usize)> {
        path(source, lua, caret_line)
            .into_iter()
            .map(|step| (step.text, step.line))
            .collect()
    }

    #[test]
    fn script_breadcrumb_uses_caret_position_on_a_function_line() {
        let cache = Cache::build(
            "default {
    state_entry() { llSay(0, \"hello\"); }
}",
            false,
            false,
        );
        let names: Vec<_> = cache.path_at(1, 24).into_iter().map(|step| step.text).collect();
        assert_eq!(names, vec!["default", "state_entry()"]);
    }

    #[test]
    fn refresh_matches_fresh_build_after_edits() {
        let base = "integer touches = 0;\ndefault {\n    touch_start(integer total) {\n        if (total > 0) {\n            llSay(PUBLIC_CHANNEL, \"hi\");\n        }\n    }\n}\n";
        let edits = [
            format!("// note\n{base}"),
            base.replace("touches +=", "touches += 1 +"),
            base.replace("llSay(PUBLIC_CHANNEL, \"hi\");\n", ""),
            base.replace("total > 0", "total > 9"),
            base.replace("\"hi\"", "\"hello\""),
            base.replacen('{', "{\n        integer extra = 1;", 1),
            base.replace("\n", "\n\n"),
            format!("/*\n{base}"),
            format!("\"{base}"),
        ];
        for edited in &edits {
            let mut cache = Cache::build(base, false, false);
            let lexed: std::sync::Arc<[_]> = crate::ui::scripts::syntax::lexed(edited, false).into();
            assert!(cache.refresh(edited, false, false, &lexed), "same view and language");
            let fresh = Cache::build(edited, false, false);
            for line in 0..edited.lines().count() + 1 {
                for column in [0, 1, 5, 20] {
                    assert_eq!(
                        cache.path_at(line, column),
                        fresh.path_at(line, column),
                        "path at {line}:{column} after editing to {edited:?}"
                    );
                }
            }
        }
        // Turning a lone `/` into `//` reclassifies the first slash,
        // which sits in the unchanged byte prefix: the splice start
        // must retreat to that token or the comment keeps reading
        // as code (`/ default` instead of `default`).
        let slash_old = "/\ndefault {\n    touch_start(integer total) {\n        llSay(PUBLIC_CHANNEL, \"hi\");\n    }\n}\n";
        let slash_new = slash_old.replacen('/', "//", 1);
        let mut cache = Cache::build(slash_old, false, false);
        let lexed: std::sync::Arc<[_]> = crate::ui::scripts::syntax::lexed(&slash_new, false).into();
        assert!(cache.refresh(&slash_new, false, false, &lexed));
        let fresh = Cache::build(&slash_new, false, false);
        for line in 0..slash_new.lines().count() + 1 {
            for column in [0, 1, 5, 20] {
                assert_eq!(
                    cache.path_at(line, column),
                    fresh.path_at(line, column),
                    "slash-to-comment path at {line}:{column}"
                );
            }
        }
        // Lua goes through the refreshed tables too.
        let lua_base = "local function greet(name: string)\n    ll.Say(0, name)\nend\nll.Say(0, \"x\")\n";
        let lua_edited = lua_base.replace("greet(name", "greet(who").replace("\"x\"", "\"longer\"");
        let mut cache = Cache::build(lua_base, false, true);
        let lexed: std::sync::Arc<[_]> = crate::ui::scripts::syntax::lexed(&lua_edited, true).into();
        assert!(cache.refresh(&lua_edited, false, true, &lexed));
        let fresh = Cache::build(&lua_edited, false, true);
        for line in 0..lua_edited.lines().count() + 1 {
            assert_eq!(cache.path_at(line, 3), fresh.path_at(line, 3), "lua path at line {line}");
        }
        // A view or language switch refuses the splice.
        let mut cache = Cache::build(base, false, false);
        let lexed: std::sync::Arc<[_]> = crate::ui::scripts::syntax::lexed(base, false).into();
        assert!(!cache.refresh(base, true, false, &lexed));
    }

    #[test]
    fn lsl_nesting_yields_every_header_outermost_first() {
        let source = "default {\n    touch_start(integer n) {\n        if (n > 0) {\n            llSay(0, \"hi\");\n        }\n    }\n}\n";
        assert_eq!(
            steps(source, false, 3),
            [
                ("default".to_string(), 0),
                ("touch_start(integer n)".to_string(), 1),
                ("if (n > 0)".to_string(), 2),
            ]
        );
    }

    #[test]
    fn lsl_opening_line_is_outside_its_block_and_closing_line_inside() {
        let source = "default {\n    touch_start(integer n) {\n        if (n > 0) {\n            llSay(0, \"hi\");\n        }\n    }\n}\n";
        // On the line of touch_start's `{`: only `default` encloses it.
        assert_eq!(
            steps(source, false, 1),
            [("default".to_string(), 0)],
            "the {{ line is outside its own block"
        );
        // On the line of if's `{`: the touch block, not the if.
        assert_eq!(
            steps(source, false, 2),
            [("default".to_string(), 0), ("touch_start(integer n)".to_string(), 1)]
        );
        // On if's closing line: still inside the if.
        assert_eq!(steps(source, false, 4).len(), 3, "the closing line still counts");
        assert_eq!(steps(source, false, 4)[2].0, "if (n > 0)");
        // Below the if, on the touch block's closing line: no if any more.
        assert_eq!(
            steps(source, false, 5),
            [("default".to_string(), 0), ("touch_start(integer n)".to_string(), 1)]
        );
    }

    #[test]
    fn lsl_braces_in_comments_and_strings_open_nothing() {
        let source =
            "// { ignored\ndefault {\n    llSay(0, \"{\");\n    /* } more { */\n    if (true) /* a { note */ {\n        code;\n    }\n}\n";
        // Caret inside the if: the comment braces around it open
        // nothing, and the note drops out of the if's header text.
        assert_eq!(steps(source, false, 5), [("default".to_string(), 1), ("if (true)".to_string(), 4)]);
    }

    #[test]
    fn lsl_for_header_keeps_its_semicolons() {
        let source = "default {\n    for (integer i = 0; i < 3; ++i) {\n        code;\n    }\n}\n";
        assert_eq!(
            steps(source, false, 2),
            [("default".to_string(), 0), ("for (integer i = 0; i < 3; ++i)".to_string(), 1),]
        );
    }

    #[test]
    fn lsl_wrapped_header_reports_its_first_line() {
        let source = "default\n{\n    if (a > 0 &&\n            b > 0) {\n        code;\n    }\n}\n";
        assert_eq!(
            steps(source, false, 4),
            [("default".to_string(), 0), ("if (a > 0 && b > 0)".to_string(), 2),]
        );
    }

    #[test]
    fn lsl_unclosed_block_runs_to_the_end_and_empty_headers_are_skipped() {
        let unclosed = "default {\n    if (x) {\n        code;\n";
        assert_eq!(steps(unclosed, false, 2), [("default".to_string(), 0), ("if (x)".to_string(), 1)]);
        let anonymous = "default {\n    {\n        code;\n    }\n}\n";
        assert_eq!(steps(anonymous, false, 2), [("default".to_string(), 0)]);
        let stray_close = "}\ndefault {\n    code;\n}\n";
        assert_eq!(steps(stray_close, false, 2), [("default".to_string(), 1)]);
    }

    #[test]
    fn lua_top_level_functions_are_the_steps() {
        let source = concat!(
            "local x = 1\n",
            "local function spin(dur)\n",
            "    local s = \"end function\"\n",
            "    -- end\n",
            "    if dur then\n",
            "        tick();\n",
            "    end\n",
            "end\n",
            "function M:run()\n",
            "    local function helper()\n",
            "    end\n",
            "end\n",
        );
        // Above every function: no step (only the script name shows).
        assert!(steps(source, true, 0).is_empty(), "a caret on the global has no step");
        // Inside spin: one step, even past the `end`s in its string and
        // its comment, which must not close it early.
        assert_eq!(steps(source, true, 5), [("spin".to_string(), 1)]);
        // On helper's own line: still M:run's step, not helper's.
        assert_eq!(steps(source, true, 9), [("M:run".to_string(), 8)]);
        // After both have ended: nothing.
        let after = format!("{source}local y = 2\n");
        assert!(steps(&after, true, 12).is_empty());
    }

    #[test]
    fn lua_declaration_spellings_name_the_step() {
        let dotted = "function M.name()\n    go();\nend\n";
        assert_eq!(steps(dotted, true, 1), [("M.name".to_string(), 0)]);
        let assigned = "local tick = function()\n    go();\nend\n";
        assert_eq!(steps(assigned, true, 1), [("tick".to_string(), 0)]);
        let plain = "function run()\n    go();\nend\n";
        assert_eq!(steps(plain, true, 1), [("run".to_string(), 0)]);
        // An anonymous function handed to a call is no declaration.
        let callback = "register(function()\n    go();\nend)\n";
        assert!(steps(callback, true, 1).is_empty());
    }

    #[test]
    fn lua_if_expression_does_not_swallow_later_functions() {
        let source = "local pick = if ready then 1 else 2\nfunction first()\n    go();\nend\nfunction second()\n    go();\nend\n";
        assert_eq!(steps(source, true, 2), [("first".to_string(), 1)]);
        assert_eq!(steps(source, true, 5), [("second".to_string(), 4)]);
        // An if-expression in a loop header: its frame must not
        // swallow the loop's `do` (and with it both `end`s).
        let source = "function first()\n    while (if ready then true else false) do\n        go();\n    end\nend\nfunction second()\n    go();\nend\n";
        assert_eq!(steps(source, true, 2), [("first".to_string(), 0)]);
        assert_eq!(steps(source, true, 6), [("second".to_string(), 5)]);
    }

    #[test]
    fn lsl_header_keeps_its_string_literal() {
        let cache = Cache::build(
            "default {\n    state_entry() {\n        if (greeting == \"hi there\") {\n            llSay(0, \"x\");\n        }\n    }\n}\n",
            false,
            false,
        );
        let names: Vec<_> = cache.path_at(3, 12).into_iter().map(|step| step.text).collect();
        assert_eq!(names, vec!["default", "state_entry()", "if (greeting == \"hi there\")"]);
    }

    #[test]
    fn lua_path_at_uses_the_caret_column_on_a_shared_line() {
        let cache = Cache::build("function f() end function g()\n    go();\nend\n", false, true);
        let names: Vec<_> = cache.path_at(0, 30).into_iter().map(|step| step.text).collect();
        assert_eq!(names, vec!["g"], "the caret in g is past f's end");
        let names: Vec<_> = cache.path_at(0, 5).into_iter().map(|step| step.text).collect();
        assert_eq!(names, vec!["f"]);
    }

    #[test]
    fn lua_dotted_name_ignores_a_comment_between_its_parts() {
        let dotted = "function M -- the table\n    .run()\n    go();\nend\n";
        assert_eq!(steps(dotted, true, 2), [("M.run".to_string(), 0)]);
    }

    #[test]
    fn lsl_caret_on_a_statement_line_shows_its_function() {
        let source = "// Edit the call to clear the local warning.\ndefault\n{\n    state_entry()\n    {\n        llSay(PUBLIC_CHANNEL);\n    }\n}\n";
        let cache = Cache::build(source, false, false);
        let names: Vec<_> = cache.path_at(5, 12).into_iter().map(|step| step.text).collect();
        assert_eq!(names, vec!["default", "state_entry()"]);
        // The view builds from the shared tokenization instead.
        let tokens = crate::ui::scripts::syntax::tokenize(source, false);
        let lexed: std::sync::Arc<[_]> = crate::ui::scripts::syntax::lexed_tokens(&tokens, source).into();
        let cache = Cache::build_lexed(source, false, false, lexed.clone());
        let names: Vec<_> = cache.path_at(5, 12).into_iter().map(|step| step.text).collect();
        assert_eq!(names, vec!["default", "state_entry()"]);
    }

    #[test]
    fn cache_rebuilds_only_for_a_new_text_view_or_language() {
        let mut cache = Cache::build("default {\n}\n", false, false);
        assert!(cache.is_fresh("default {\n}\n", false, false));
        assert!(!cache.is_fresh("default {\n    x;\n}\n", false, false));
        assert!(!cache.is_fresh("default {\n}\n", true, false));
        assert!(!cache.is_fresh("default {\n}\n", false, true));
        cache = Cache::build("default {\n    x;\n}\n", false, false);
        assert!(cache.is_fresh("default {\n    x;\n}\n", false, false));
    }
}
