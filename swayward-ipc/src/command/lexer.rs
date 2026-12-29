#[derive(Default)]
pub(super) struct QuoteState {
    open: Option<char>,
    escaped: bool,
}

#[derive(PartialEq, Eq)]
pub(super) enum QuoteStep {
    /// Unquoted and unescaped, so the caller may treat it as a delimiter.
    Bare,
    /// A character inside quotes, a backslash, or the character it escapes.
    Literal,
    /// An opening or closing quote, removable by callers that unquote.
    Quote,
}

impl QuoteState {
    pub(super) fn step(&mut self, ch: char) -> QuoteStep {
        if std::mem::take(&mut self.escaped) {
            QuoteStep::Literal
        } else if ch == '\\' {
            self.escaped = true;
            QuoteStep::Literal
        } else if let Some(open) = self.open {
            if ch == open {
                self.open = None;
                QuoteStep::Quote
            } else {
                QuoteStep::Literal
            }
        } else if matches!(ch, '\'' | '"') {
            self.open = Some(ch);
            QuoteStep::Quote
        } else {
            QuoteStep::Bare
        }
    }
}

pub(super) fn split_commands(input: &str) -> Vec<(&str, Option<char>)> {
    let mut commands = Vec::new();
    let mut start = 0;
    let mut quotes = QuoteState::default();
    let mut brackets = 0;
    for (index, ch) in input.char_indices() {
        if quotes.step(ch) != QuoteStep::Bare {
            continue;
        }
        match ch {
            '[' => brackets += 1,
            ']' => brackets = (brackets - 1).max(0),
            ';' | ',' | '\0' if brackets == 0 => {
                commands.push((input.get(start..index).unwrap_or_default(), Some(ch)));
                start = index + ch.len_utf8();
            }
            _ => {}
        }
    }
    commands.push((input.get(start..).unwrap_or_default(), None));
    commands
}

pub(super) fn criteria_end(input: &str) -> Option<usize> {
    let mut quotes = QuoteState::default();
    input
        .char_indices()
        .skip(1)
        .find(|&(_, ch)| quotes.step(ch) == QuoteStep::Bare && ch == ']')
        .map(|(index, _)| index)
}

/// The arguments sway's `execute_command` hands a handler: the
/// [`sway_split_args`] tokens, where one that starts with a quote loses all
/// its quotes and any other keeps them (`sway/sway/commands.c:264-273`). So
/// `[title="a b"]` and `--title="a b"` keep their quotes, and a quoted empty
/// argument such as `""` stays an empty word.
pub(super) fn sway_argv(input: &str) -> Vec<String> {
    sway_split_args(input)
        .into_iter()
        .map(|token| {
            if token.starts_with(['\'', '"']) {
                strip_sway_quotes(token)
            } else {
                token.to_owned()
            }
        })
        .collect()
}

/// Sway's `strip_quotes` (`sway/common/stringop.c:26-51`).
pub(super) fn strip_sway_quotes(value: &str) -> String {
    let mut quotes = QuoteState::default();
    value
        .chars()
        .filter(|&ch| quotes.step(ch) != QuoteStep::Quote)
        .collect()
}

/// Split `input` into arguments with every quote removed, inside a token as
/// well as around it. Only `mode` reads its arguments this way: sway leaves
/// their quotes in place and its handler strips the mode name itself
/// (`sway/sway/commands.c:266-268`, `sway/sway/commands/mode.c:42`).
pub(super) fn words(input: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut started = false;
    let mut quotes = QuoteState::default();
    for ch in input.chars() {
        match quotes.step(ch) {
            QuoteStep::Quote => started = true,
            QuoteStep::Bare if ch.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            _ => {
                word.push(ch);
                started = true;
            }
        }
    }
    if started {
        words.push(word);
    }
    words
}

pub(super) fn unquote(value: &str) -> &str {
    value
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .or_else(|| {
            value
                .strip_prefix('\'')
                .and_then(|value| value.strip_suffix('\''))
        })
        .unwrap_or(value)
}

/// Sway's `join_args` (`sway/common/stringop.c:265-284`). The arguments
/// already lost the quotes sway strips, so any left are data.
pub(super) fn join_words(words: &[&str]) -> String {
    words.join(" ")
}

/// How many tokens sway's `split_args` makes of `input`. A `[...]` block
/// outside quotes is one token whatever it contains
/// (`sway/common/stringop.c:92-142`).
pub(super) fn sway_argc(input: &str) -> usize {
    sway_split_args(input).len()
}

/// Sway's `split_args` tokens as raw slices of `input`: quote characters and
/// backslashes stay in place, and a `[...]` block outside quotes is one token
/// (`sway/common/stringop.c:92-142`).
pub(super) fn sway_split_args(input: &str) -> Vec<&str> {
    const WHITESPACE: &[char] = &[' ', '\x0c', '\n', '\r', '\t', '\x0b'];
    let mut tokens = Vec::new();
    let mut start = None;
    let mut quotes = QuoteState::default();
    let mut in_brackets = false;
    for (index, ch) in input.char_indices() {
        if start.is_none() {
            if WHITESPACE.contains(&ch) {
                continue;
            }
            start = Some(index);
        }
        if quotes.step(ch) != QuoteStep::Bare {
            continue;
        }
        match ch {
            '[' => in_brackets = true,
            ']' => in_brackets = false,
            _ if !in_brackets && WHITESPACE.contains(&ch) => {
                if let Some(token) = start.take().and_then(|start| input.get(start..index)) {
                    tokens.push(token);
                }
            }
            _ => {}
        }
    }
    if let Some(token) = start.and_then(|start| input.get(start..)) {
        tokens.push(token);
    }
    tokens
}
