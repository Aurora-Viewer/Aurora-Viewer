//! Smaller scripts: what an LSL script carries in memory and runs at load
//! time, taken out without changing what it does. The ideas follow the
//! optimizer of lsl-lsp (Sekkmer/lsl-lsp, `packages/core/src/ast/optimize.ts`:
//! `dropDefaultInitializers`, `dropNoOpCasts`, `shrinkNames`), rewritten for
//! the preprocessor's token stream: there is no type checker here, so only a
//! rewrite that holds for every type the script can use is made.

use super::lex::{self, Kind};
use super::lsl::replace;
use std::collections::{HashMap, HashSet};

const TYPES: [&str; 8] = ["integer", "float", "string", "key", "vector", "rotation", "quaternion", "list"];

/// The LSL words of two letters that a generated name must not take: a
/// longer one cannot come out of [`short_name`].
const RESERVED: [&str; 2] = ["do", "if"];

fn is_type(word: &str) -> bool {
    TYPES.contains(&word)
}

fn limit() -> String {
    aurora_i18n::tr!("script-preproc-expansion-limit").into()
}

/// The text with what `first` points at dropped, and again, until it points at
/// nothing: a pass gives the byte range of the first place it can rewrite, in
/// the tokens of the text as it stands. Each round re-reads what it made, so
/// that one rewrite can expose another (a cast inside a cast) with no token
/// index going stale; a text that never settles is refused, not looped on.
fn without(source: &str, mut first: impl FnMut(&[lex::Token]) -> Option<(usize, usize)>) -> Result<String, String> {
    let mut text = source.to_owned();
    for _ in 0..1000 {
        let tokens = lex::code(&text);
        let Some((start, end)) = first(&tokens) else {
            return Ok(text);
        };
        text = replace(&text, start, end, "")?;
    }
    Err(limit())
}

/// Drop the initializer of a declaration that gives the type's own default:
/// `integer count = 0;` becomes `integer count;`. LSL initializes a variable to
/// that value anyway, so the constant and the store it takes at load time (or
/// at each pass through the declaration) go away.
pub(super) fn defaults(source: &str) -> Result<String, String> {
    without(source, |tokens| {
        for at in 0..tokens.len() {
            if tokens[at].kind != Kind::Word || !is_type(&tokens[at].text) {
                continue;
            }
            let (Some(name), Some(equals)) = (tokens.get(at + 1), tokens.get(at + 2)) else {
                continue;
            };
            if name.kind != Kind::Word || equals.text != "=" {
                continue;
            }
            // the initializer ends at the first `;` outside brackets and the
            // braces of a function body
            let mut depth = 0i32;
            let mut end = None;
            for (i, token) in tokens.iter().enumerate().skip(at + 3) {
                match token.text.as_str() {
                    "(" | "[" | "{" => depth += 1,
                    ")" | "]" | "}" => depth -= 1,
                    ";" if depth == 0 => {
                        end = Some(i);
                        break;
                    }
                    _ => {}
                }
                if depth < 0 {
                    break;
                }
            }
            let Some(end) = end else { continue };
            if !is_default(&tokens[at].text, &tokens[at + 3..end]) {
                continue;
            }
            return Some((name.end, tokens[end].start));
        }
        None
    })
}

/// Do these tokens give exactly the default value of `kind`?
fn is_default(kind: &str, initializer: &[lex::Token]) -> bool {
    // a number of the type's default (`0`, `0.0`, `0.0f`)
    let number = |at: usize, zero: bool| -> bool {
        initializer.get(at).is_some_and(|t| {
            t.kind == Kind::Number
                && t.text
                    .trim_end_matches(['f', 'F'])
                    .parse::<f64>()
                    .is_ok_and(|n| if zero { n == 0.0 } else { n == 1.0 })
        })
    };
    match kind {
        // a zero, as the type writes it: `0`, `0.0`, `-0.0`
        "integer" | "float" => initializer.len() == 1 && (number(0, true) || initializer[0].text == "FALSE"),
        "string" => initializer.len() == 1 && initializer[0].kind == Kind::String && initializer[0].text == "\"\"",
        "key" => initializer.len() == 1 && initializer[0].text == "NULL_KEY",
        "list" => initializer.len() == 2 && initializer[0].text == "[" && initializer[1].text == "]",
        "vector" => {
            initializer.len() == 1 && initializer[0].text == "ZERO_VECTOR"
                || initializer.len() == 7
                    && initializer[0].text == "<"
                    && number(1, true)
                    && initializer[2].text == ","
                    && number(3, true)
                    && initializer[4].text == ","
                    && number(5, true)
                    && initializer[6].text == ">"
        }
        // `ZERO_ROTATION` is <0, 0, 0, 1>
        _ => {
            initializer.len() == 1 && initializer[0].text == "ZERO_ROTATION"
                || initializer.len() == 9
                    && initializer[0].text == "<"
                    && number(1, true)
                    && initializer[2].text == ","
                    && number(3, true)
                    && initializer[4].text == ","
                    && number(5, true)
                    && initializer[6].text == ","
                    && number(7, false)
                    && initializer[8].text == ">"
        }
    }
}

/// Drop a cast that casts a name to its own type: `(string)name` where every
/// declaration of `name` is a string. LSL compiles the cast to a call that
/// returns its argument unchanged; a name the script declares with one type
/// throughout is the only case the token stream can decide (no scope is told
/// apart here, so a name declared twice with two types keeps its casts).
pub(super) fn casts(source: &str) -> Result<String, String> {
    // The type of every declared name, or none when the script declares it
    // with two (a local of another function). Casts are all this pass drops,
    // so one reading of the declarations holds for every round.
    let mut types: HashMap<&str, Option<&'static str>> = HashMap::new();
    let declared = lex::code(source);
    for (at, token) in declared.iter().enumerate() {
        if token.kind != Kind::Word {
            continue;
        }
        let Some(kind) = TYPES.iter().copied().find(|kind| token.text.as_str() == *kind) else {
            continue;
        };
        // `(integer)x` names a type but declares nothing: a cast's type is
        // followed by its `)`, a parameter's or a variable's by its name
        let Some(name) = declared.get(at + 1) else { continue };
        if name.kind != Kind::Word {
            continue;
        }
        types
            .entry(name.text.as_str())
            .and_modify(|known| {
                if *known != Some(kind) {
                    *known = None;
                }
            })
            .or_insert(Some(kind));
    }
    without(source, |tokens| {
        for at in 0..tokens.len() {
            if tokens[at].text != "(" {
                continue;
            }
            let Some(kind) = TYPES
                .iter()
                .copied()
                .find(|kind| tokens.get(at + 1).is_some_and(|t| t.kind == Kind::Word && t.text.as_str() == *kind))
            else {
                continue;
            };
            let (Some(close), Some(name)) = (tokens.get(at + 2), tokens.get(at + 3)) else {
                continue;
            };
            if close.text != ")" || name.kind != Kind::Word {
                continue;
            }
            if types.get(name.text.as_str()) != Some(&Some(kind)) {
                continue;
            }
            return Some((tokens[at].start, close.end));
        }
        None
    })
}

/// Rename the globals, functions and states (but `default`) to short names.
/// The compiler keeps every one of those names in the script it builds, so
/// short ones take a little less memory; the source of a link is not changed,
/// only what is uploaded. A generated name is never one the script already
/// uses anywhere (so no local can start to shadow what it is not meant to),
/// and a name already shorter than the new one is left alone.
pub(super) fn names(source: &str) -> Result<String, String> {
    let tokens = lex::code(source);
    let Some(mut at) = tokens.iter().position(|t| t.text == "default") else {
        return Ok(source.into());
    };
    let mut declared: Vec<String> = Vec::new();
    let mut reader = 0;
    while reader < at {
        let typed = is_type(&tokens[reader].text);
        let name = reader + usize::from(typed);
        let Some(token) = tokens.get(name) else { return Ok(source.into()) };
        if token.kind != Kind::Word {
            return Ok(source.into());
        }
        let Some(next) = tokens.get(name + 1) else {
            return Ok(source.into());
        };
        let end = if next.text == "(" {
            let Some(args) = lex::close(&tokens, name + 1, "(", ")") else {
                return Ok(source.into());
            };
            let Some(end) = lex::close(&tokens, args + 1, "{", "}") else {
                return Ok(source.into());
            };
            end
        } else {
            if !typed {
                return Ok(source.into());
            }
            let Some(end) = (name + 1..tokens.len()).find(|i| tokens[*i].text == ";") else {
                return Ok(source.into());
            };
            end
        };
        declared.push(token.text.clone());
        reader = end + 1;
    }
    // the states after `default`: a state's name is in the script too
    while at < tokens.len() {
        match tokens[at].text.as_str() {
            "default" => {
                let Some(end) = lex::close(&tokens, at + 1, "{", "}") else {
                    return Ok(source.into());
                };
                at = end + 1;
            }
            "state" => {
                let Some(name) = tokens.get(at + 1) else { return Ok(source.into()) };
                if name.kind != Kind::Word {
                    return Ok(source.into());
                }
                declared.push(name.text.clone());
                let Some(end) = lex::close(&tokens, at + 2, "{", "}") else {
                    return Ok(source.into());
                };
                at = end + 1;
            }
            _ => return Ok(source.into()),
        }
    }
    let mut taken: HashSet<String> = RESERVED.iter().map(|word| (*word).to_owned()).collect();
    taken.extend(tokens.iter().filter(|t| t.kind == Kind::Word).map(|t| t.text.clone()));
    let mut renamed: HashMap<&str, String> = HashMap::new();
    let mut serial = 0;
    for name in &declared {
        let next = loop {
            let candidate = short_name(serial);
            serial += 1;
            if !taken.contains(&candidate) {
                break candidate;
            }
        };
        if next.len() < name.len() {
            taken.insert(next.clone());
            renamed.insert(name.as_str(), next);
        }
    }
    if renamed.is_empty() {
        return Ok(source.into());
    }
    // every use in the code, but not a member (`v.x`) and not a string
    let mut output = String::with_capacity(source.len());
    let mut from = 0;
    for (i, token) in tokens.iter().enumerate() {
        if token.kind != Kind::Word || i > 0 && tokens[i - 1].text == "." {
            continue;
        }
        let Some(next) = renamed.get(token.text.as_str()) else { continue };
        output.push_str(&source[from..token.start]);
        output.push_str(next);
        from = token.end;
    }
    output.push_str(&source[from..]);
    Ok(output)
}

/// What a script weighs in the simulator's Mono VM, roughly: its code and its
/// data, read off the tokens. The figure is meant to compare two texts of the
/// same script -- before a pass and after it -- not to predict the region's
/// `OBJECT_SCRIPT_MEMORY`; the constants below stand for the slots, the names
/// and the instructions a compiler gives the tokens.
pub(crate) fn estimate(source: &str) -> usize {
    /// The script's own frame, and the table of its globals.
    const FIXED: usize = 512;
    /// A name, a reference, an instruction, and the bytes of the name itself.
    const WORD: usize = 4;
    /// A declared variable, with its box.
    const SLOT: usize = 24;
    /// A function, with its frame and its return slot.
    const FUNCTION: usize = 32;
    /// A number or a vector's component.
    const NUMBER: usize = 8;

    let tokens = lex::code(source);
    let mut bytes = FIXED;
    for (at, token) in tokens.iter().enumerate() {
        bytes += match token.kind {
            Kind::Word => {
                let typed = at > 0 && tokens[at - 1].kind == Kind::Word && is_type(&tokens[at - 1].text);
                // a name keeps its bytes in the script the compiler builds,
                // a declaration its slot, a function its frame
                if typed && tokens.get(at + 1).is_some_and(|t| t.text == "(") {
                    FUNCTION + token.text.len()
                } else if typed {
                    SLOT + token.text.len()
                } else {
                    WORD + token.text.len()
                }
            }
            Kind::Number => NUMBER,
            Kind::String => 8 + token.text.chars().count(),
            Kind::Symbol => 2,
            Kind::Comment | Kind::Space | Kind::Empty => 0,
        };
    }
    bytes
}

/// A constant global: what it is once, and what it says wherever it is read.
struct Constant {
    name: String,
    value: String,
    /// The first and the last byte of its declaration, `integer NAME = 5;`.
    declaration: (usize, usize),
}

/// Fold a constant global into its uses and drop the declaration: a global
/// costs the script a slot and, with it, a store at load time, while its value
/// written where it is read costs nothing more. A name used once, or whose
/// value is longer than its name, is left alone: no scope is told apart here,
/// so a name declared twice (a parameter, a local) or written anywhere stays a
/// variable.
pub(super) fn consts(source: &str) -> Result<String, String> {
    let tokens = lex::code(source);
    // every declaration of a name: a type, then the name it declares
    let mut declared: HashMap<&str, usize> = HashMap::new();
    for at in 0..tokens.len() {
        if tokens[at].kind != Kind::Word || !is_type(&tokens[at].text) {
            continue;
        }
        if let Some(name) = tokens.get(at + 1).filter(|name| name.kind == Kind::Word) {
            *declared.entry(name.text.as_str()).or_default() += 1;
        }
    }
    // the constant globals, at the top level
    let mut constants: Vec<Constant> = Vec::new();
    let mut depth = 0i32;
    let mut at = 0;
    while at < tokens.len() {
        match tokens[at].text.as_str() {
            "{" => depth += 1,
            "}" => depth -= 1,
            _ => {}
        }
        let typed = tokens[at].kind == Kind::Word && is_type(&tokens[at].text) && (at == 0 || tokens[at - 1].text != "(");
        if depth == 0
            && typed
            && let Some((end, value)) = constant_declaration(&tokens, at)
        {
            constants.push(Constant {
                name: tokens[at + 1].text.clone(),
                value,
                declaration: (tokens[at].start, tokens[end].end),
            });
            at = end + 1;
            continue;
        }
        at += 1;
    }
    // the reads of each one, and the edits
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    for constant in &constants {
        if declared.get(constant.name.as_str()) != Some(&1) {
            continue;
        }
        let mut reads = Vec::new();
        let mut written = false;
        for at in 0..tokens.len() {
            let token = &tokens[at];
            if token.kind != Kind::Word || token.text != constant.name {
                continue;
            }
            // the declaration's own name: its value is the initializer
            if token.start >= constant.declaration.0 && token.end <= constant.declaration.1 {
                continue;
            }
            if at > 0 && tokens[at - 1].text == "." {
                continue;
            }
            let after = tokens.get(at + 1).map_or("", |next| next.text.as_str());
            let before = at.checked_sub(1).map_or("", |at| tokens[at].text.as_str());
            let writes = ["=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>=", "++", "--"];
            // a name a state, a jump or a label is called by is the script's
            // structure, not the global's value
            if writes.contains(&after) || matches!(before, "++" | "--" | "state" | "jump" | "@") {
                written = true;
                break;
            }
            reads.push(at);
        }
        if written || (!reads.is_empty() && constant.value.len() > constant.name.len()) {
            continue;
        }
        edits.push((constant.declaration.0, constant.declaration.1, String::new()));
        for at in reads {
            edits.push((tokens[at].start, tokens[at].end, constant.value.clone()));
        }
    }
    if edits.is_empty() {
        return Ok(source.into());
    }
    edits.sort_by_key(|(start, _, _)| *start);
    splice(source, &edits)
}

/// The declaration a constant global can be, when `at` starts one: the index
/// of its `;` and the text of its value (a number, a string, a constant of the
/// language, or a vector or rotation literal).
fn constant_declaration(tokens: &[lex::Token], at: usize) -> Option<(usize, String)> {
    const NAMED: [&str; 9] = [
        "TRUE",
        "FALSE",
        "NULL_KEY",
        "ZERO_VECTOR",
        "ZERO_ROTATION",
        "PI",
        "TWO_PI",
        "PI_BY_TWO",
        "DEG_TO_RAD",
    ];
    if tokens.get(at + 1).is_none_or(|name| name.kind != Kind::Word) {
        return None;
    }
    if tokens.get(at + 2).is_none_or(|equals| equals.text != "=") {
        return None;
    }
    let mut depth = 0i32;
    let mut end = at + 3;
    loop {
        let token = tokens.get(end)?;
        match token.text.as_str() {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => depth -= 1,
            ";" if depth == 0 => break,
            _ => {}
        }
        if depth < 0 {
            return None;
        }
        end += 1;
    }
    if end == at + 3 {
        return None;
    }
    let value = &tokens[at + 3..end];
    let simple = value.len() == 1
        && match value[0].kind {
            Kind::Number | Kind::String => true,
            Kind::Word => NAMED.contains(&value[0].text.as_str()),
            _ => false,
        };
    // a vector or a rotation: `<` numbers and commas `>`
    let vector = value.len() >= 5
        && value[0].text == "<"
        && value[value.len() - 1].text == ">"
        && value[1..value.len() - 1]
            .iter()
            .all(|token| token.kind == Kind::Number || matches!(token.text.as_str(), "," | "-" | "+"));
    if !simple && !vector {
        return None;
    }
    Some((end, lex::join(value)))
}

/// The source with `edits` (sorted, disjoint) applied: each place replaced by
/// its text. The lines are kept, so a diagnostic still points at its own line.
fn splice(source: &str, edits: &[(usize, usize, String)]) -> Result<String, String> {
    let grown: isize = edits
        .iter()
        .map(|(start, end, text)| text.len() as isize - (*end - *start) as isize)
        .sum();
    if source.len() as isize + grown > aurora_net::scripts::MAX_SOURCE as isize {
        return Err(aurora_i18n::tr!("script-source-too-large").into());
    }
    let mut output = String::with_capacity(source.len().saturating_add_signed(grown));
    let mut from = 0;
    for (start, end, text) in edits {
        if *start < from {
            continue;
        }
        output.push_str(&source[from..*start]);
        output.push_str(text);
        from = *end;
    }
    output.push_str(&source[from..]);
    Ok(output)
}

/// A function the passes can move, as read from the top level of the source.
struct Helper {
    name: String,
    /// The first and the last byte of its declaration.
    declaration: (usize, usize),
    /// Its parameters: their types and names, in order.
    parameters: Vec<(String, String)>,
    /// The first and the last byte of its body, braces in.
    body: (usize, usize),
    /// Whether its body returns anywhere.
    returns: bool,
}

/// Inline a helper called once, when the text does not grow: its parameters
/// become locals of a block at the call, its body moves there, and the
/// declaration goes, so the call and the return are gone from what the region
/// compiles. A helper that returns, or that is called twice, is left where it
/// is: a `return` at a call site is another statement, and a second call would
/// write the body twice. The body keeps its own indentation -- the pass is off
/// by default, for the reader of what another viewer opens.
pub(super) fn inline(source: &str) -> Result<String, String> {
    let mut text = source.to_owned();
    for _ in 0..32 {
        let Some(next) = inline_one(&text)? else {
            return Ok(text);
        };
        text = next;
    }
    Err(limit())
}

/// One helper inlined, when one can be without growing the text.
fn inline_one(source: &str) -> Result<Option<String>, String> {
    let tokens = lex::code(source);
    let mut helpers: Vec<Helper> = Vec::new();
    let mut depth = 0i32;
    let mut at = 0;
    while at < tokens.len() {
        match tokens[at].text.as_str() {
            "{" => {
                depth += 1;
                at += 1;
                continue;
            }
            "}" => {
                depth -= 1;
                at += 1;
                continue;
            }
            _ => {}
        }
        let named = tokens[at].kind == Kind::Word
            && !is_type(&tokens[at].text)
            && !matches!(tokens[at].text.as_str(), "default" | "state")
            && (at == 0 || tokens[at - 1].text != ".");
        let typed = is_type(&tokens[at].text) && (at == 0 || tokens[at - 1].text != "(");
        if depth == 0
            && (named || typed)
            && let Some(helper) = helper_at(&tokens, at)
        {
            at = tokens
                .iter()
                .position(|token| token.end == helper.declaration.1)
                .map_or(at + 1, |end| end + 1);
            helpers.push(helper);
            continue;
        }
        at += 1;
    }
    for helper in helpers {
        if helper.returns {
            continue;
        }
        let occurrences: Vec<usize> = tokens
            .iter()
            .enumerate()
            .filter(|(at, token)| {
                token.kind == Kind::Word
                    && token.text == helper.name
                    && !(token.start >= helper.declaration.0 && token.end <= helper.declaration.1)
                    && (*at == 0 || tokens[*at - 1].text != ".")
            })
            .map(|(at, _)| at)
            .collect();
        // read, passed along or called twice: only a lone call moves
        let [call] = occurrences[..] else { continue };
        // a call of its own body is the recursion, not a caller
        if tokens[call].start > helper.declaration.0 && tokens[call].end < helper.declaration.1 {
            continue;
        }
        if tokens.get(call + 1).is_none_or(|token| token.text != "(") {
            continue;
        }
        let Some(close) = lex::close(&tokens, call + 1, "(", ")") else {
            continue;
        };
        if tokens.get(close + 1).is_none_or(|token| token.text != ";") {
            continue;
        }
        // a call that is a statement of its own: after `{`, `}`, `;`, `do` or
        // `else`, never a condition's
        let statement = call == 0 || matches!(tokens[call - 1].text.as_str(), "{" | "}" | ";" | "do" | "else");
        if !statement {
            continue;
        }
        let arguments = split_arguments(&tokens, call + 1, close);
        if arguments.len() != helper.parameters.len() {
            continue;
        }
        let mut block = String::from("{");
        for ((kind, name), argument) in helper.parameters.iter().zip(&arguments) {
            block.push_str(&format!(" {kind} {name} = {};", lex::join(argument)));
        }
        // the body without its own braces, inside the block's
        block.push_str(&source[helper.body.0 + 1..helper.body.1 - 1]);
        block.push('}');
        let mut edits = vec![
            (helper.declaration.0, helper.declaration.1, String::new()),
            (tokens[call].start, tokens[close + 1].end, block),
        ];
        edits.sort_by_key(|(start, _, _)| *start);
        let inlined = splice(source, &edits)?;
        if estimate(&inlined) > estimate(source) {
            continue;
        }
        return Ok(Some(inlined));
    }
    Ok(None)
}

/// The function a declaration at `at` starts, if it is one.
fn helper_at(tokens: &[lex::Token], at: usize) -> Option<Helper> {
    let typed = is_type(&tokens[at].text);
    let name = tokens.get(at + usize::from(typed))?;
    if name.kind != Kind::Word {
        return None;
    }
    let open = at + usize::from(typed) + 1;
    if tokens.get(open).is_none_or(|token| token.text != "(") {
        return None;
    }
    let close = lex::close(tokens, open, "(", ")")?;
    if tokens.get(close + 1).is_none_or(|token| token.text != "{") {
        return None;
    }
    let body_close = lex::close(tokens, close + 1, "{", "}")?;
    let mut parameters = Vec::new();
    for part in split_arguments(tokens, open, close) {
        let [kind, name] = part else { return None };
        if kind.kind != Kind::Word || name.kind != Kind::Word || !is_type(&kind.text) {
            return None;
        }
        parameters.push((kind.text.clone(), name.text.clone()));
    }
    let returns = tokens[close + 2..body_close]
        .iter()
        .any(|token| token.kind == Kind::Word && token.text == "return");
    Some(Helper {
        name: name.text.clone(),
        declaration: (tokens[at].start, tokens[body_close].end),
        parameters,
        body: (tokens[close + 1].start, tokens[body_close].end),
        returns,
    })
}

/// The arguments between the brackets at `open` and `close`, split on the
/// commas of their own depth. A `<` opens a vector where a value belongs.
fn split_arguments(tokens: &[lex::Token], open: usize, close: usize) -> Vec<&[lex::Token]> {
    let mut arguments = Vec::new();
    let mut depth = 0i32;
    let mut start = open + 1;
    for at in open + 1..close {
        let value_before = at > 0 && matches!(tokens[at - 1].text.as_str(), "(" | "," | "=" | "[" | "{" | "return");
        match tokens[at].text.as_str() {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => depth -= 1,
            "<" if value_before => depth += 1,
            ">" if depth > 0 => depth -= 1,
            "," if depth == 0 && at > open + 1 => {
                arguments.push(&tokens[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    if start < close {
        arguments.push(&tokens[start..close]);
    }
    arguments
}

/// The serial-th short name: a, b, …, z, aa, ab, …
fn short_name(mut serial: usize) -> String {
    let mut letters = Vec::new();
    loop {
        letters.push(char::from(b'a' + (serial % 26) as u8));
        serial /= 26;
        if serial == 0 {
            break;
        }
        serial -= 1;
    }
    letters.iter().rev().collect()
}
