//! Sway's window criteria: the `[app_id="..."]` block a command is scoped
//! with, a window rule matches on, and `for_window` stores.
//!
//! A [`Criteria`] is parsed once, when the command it belongs to is parsed,
//! and keeps its compiled regexes for every later match. `con_id=__focused__`
//! is the one token whose value depends on when the command runs, so it is
//! stored unresolved and read from the [`Focus`] a match is given.

use std::fmt;
use std::str::FromStr;

use pcre2::bytes::{Regex, RegexBuilder};

#[derive(Debug, Clone)]
pub enum Pattern {
    Regex(Regex),
    Focused,
}

impl Pattern {
    fn parse(value: &str) -> Result<Self, String> {
        if value == "__focused__" {
            Ok(Self::Focused)
        } else {
            RegexBuilder::new()
                .ucp(true)
                .build(value)
                .map(Self::Regex)
                .map_err(|error| {
                    let message = error.to_string();
                    let message = message
                        .rsplit_once(": ")
                        .map_or(message.as_str(), |(_, tail)| tail);
                    format!("Regex compilation for '{value}' failed: {message}")
                })
        }
    }

    fn matches(&self, value: Option<&str>, focused: Option<&str>) -> bool {
        let value = value.unwrap_or("");
        match self {
            Self::Regex(regex) => regex.is_match(value.as_bytes()).unwrap_or(false),
            Self::Focused => focused.is_some_and(|focused| value == focused),
        }
    }
}

/// How sway reads the window value a pattern is matched against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    /// A view property sway always has, comparing an absent one as empty.
    View,
    /// Metadata sway skips a view for when it has none, so an absent value
    /// never matches, not even an empty pattern.
    Metadata,
    /// The view's marks, any one of which may match. `__focused__` has no
    /// mark to compare with, so it never matches one.
    Marks,
}

/// Reads the window value one criteria token matches against, `None` when
/// the window has none.
type Value = for<'a> fn(&'a WindowInfo<'a>) -> Option<&'a str>;

/// One pattern-valued criteria token.
struct Field {
    /// The token as it is written in a criteria block.
    name: &'static str,
    source: Source,
    value: Value,
}

/// Every pattern-valued token, in one table: the parser, the emptiness test
/// and the matcher all read it, so a new criterion is added in one place.
/// The order fixes each pattern's slot in [`Criteria::patterns`].
const FIELDS: [Field; 9] = [
    Field {
        name: "title",
        source: Source::View,
        value: |window| window.title,
    },
    Field {
        name: "shell",
        source: Source::View,
        value: |window| window.shell,
    },
    Field {
        name: "app_id",
        source: Source::View,
        value: |window| window.app_id,
    },
    Field {
        name: "con_mark",
        source: Source::Marks,
        value: |_| None,
    },
    Field {
        name: "workspace",
        source: Source::View,
        value: |window| window.workspace,
    },
    Field {
        name: "sandbox_engine",
        source: Source::Metadata,
        value: |window| window.sandbox_engine,
    },
    Field {
        name: "sandbox_app_id",
        source: Source::Metadata,
        value: |window| window.sandbox_app_id,
    },
    Field {
        name: "sandbox_instance_id",
        source: Source::Metadata,
        value: |window| window.sandbox_instance_id,
    },
    Field {
        name: "tag",
        source: Source::Metadata,
        value: |window| window.tag,
    },
];

/// The slot `con_mark` occupies, the one pattern a container can match on.
const CON_MARK: usize = 3;

fn field_index(name: &str) -> Option<usize> {
    FIELDS.iter().position(|field| field.name == name)
}

/// A `con_id` value. `__focused__` names whatever the seat has focused when
/// the command runs, which is not known when it is parsed
/// (`sway/sway/criteria.c:682-690`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConId {
    Focused,
    Id(u64),
}

impl ConId {
    fn resolve(self, focus: &Focus<'_>) -> u64 {
        match self {
            Self::Focused => focus.con_id.unwrap_or(0),
            Self::Id(id) => id,
        }
    }
}

/// A parsed criteria block, with the text it was written as.
///
/// Two criteria are equal when their text is, which is the identity sway
/// gives a `for_window` rule: it compares the criteria it already stored
/// rather than what they match.
#[derive(Debug, Default, Clone)]
pub struct Criteria {
    raw: String,
    patterns: [Option<Pattern>; FIELDS.len()],
    con_id: Option<ConId>,
    urgent: Option<Urgent>,
    floating: bool,
    tiling: bool,
    all: bool,
    pid: Option<u32>,
}

impl PartialEq for Criteria {
    fn eq(&self, other: &Self) -> bool {
        self.raw == other.raw
    }
}

impl Eq for Criteria {}

impl PartialEq<str> for Criteria {
    fn eq(&self, other: &str) -> bool {
        self.raw == other
    }
}

impl PartialEq<&str> for Criteria {
    fn eq(&self, other: &&str) -> bool {
        self.raw == *other
    }
}

impl std::hash::Hash for Criteria {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.raw.hash(state);
    }
}

impl fmt::Display for Criteria {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.raw)
    }
}

/// A refused criteria token, before it is known whether sway accepts the
/// block it is in.
///
/// The X11-only tokens are the one refusal sway may still accept, so that is
/// carried as a field by the arm that builds it rather than read back out of
/// the message text.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Refusal {
    message: String,
    /// The token is one sway only has on X11, which swayward does not run.
    x11_only: bool,
}

impl Refusal {
    /// The refusal of a criterion sway only has on X11.
    fn x11_only(name: &str) -> Self {
        Self {
            message: format!("X11-only criterion '{name}' is unsupported"),
            x11_only: true,
        }
    }
}

impl<T: Into<String>> From<T> for Refusal {
    fn from(message: T) -> Self {
        Self {
            message: message.into(),
            x11_only: false,
        }
    }
}

/// Why a criteria block was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CriteriaError {
    message: String,
    /// Whether sway accepts this block although swayward refuses it, which
    /// makes the refusal a gap rather than a mistake.
    sway_accepts: bool,
}

impl CriteriaError {
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Whether sway accepts the block this refuses.
    pub fn sway_accepts(&self) -> bool {
        self.sway_accepts
    }

    pub fn into_message(self) -> String {
        self.message
    }
}

impl fmt::Display for CriteriaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Urgent {
    Latest,
    Oldest,
}

#[derive(Default)]
pub struct WindowInfo<'a> {
    pub title: Option<&'a str>,
    pub shell: Option<&'a str>,
    pub app_id: Option<&'a str>,
    pub marks: &'a [String],
    pub con_id: u64,
    pub urgent_since: Option<std::time::Duration>,
    pub workspace: Option<&'a str>,
    pub floating: bool,
    pub pid: Option<u32>,
    pub sandbox_engine: Option<&'a str>,
    pub sandbox_app_id: Option<&'a str>,
    pub sandbox_instance_id: Option<&'a str>,
    pub tag: Option<&'a str>,
}

/// What `__focused__` resolves against while a criteria block is matched.
///
/// The two halves are not the same node: a pattern compares against the
/// focused view, while `con_id` takes sway's `seat_get_focused_container`,
/// which may be a split container with no view in it
/// (`sway/sway/criteria.c:193-197, 453-465, 682-690`).
#[derive(Default)]
pub struct Focus<'a> {
    pub view: WindowInfo<'a>,
    pub con_id: Option<u64>,
}

impl Criteria {
    /// The block as it was written, which is its identity.
    pub fn raw(&self) -> &str {
        &self.raw
    }

    pub fn matches_unmapped(
        &self,
        title: Option<&str>,
        app_id: Option<&str>,
        pid: Option<u32>,
    ) -> bool {
        self.matches(
            &WindowInfo {
                title,
                shell: Some("xdg_shell"),
                app_id,
                pid,
                ..Default::default()
            },
            &Focus::default(),
        )
    }

    pub fn urgent(&self) -> Option<Urgent> {
        self.urgent
    }

    pub fn matches_container(&self, con_id: u64, marks: &[String], focus: &Focus<'_>) -> bool {
        let con_mark = self.patterns.get(CON_MARK).and_then(Option::as_ref);
        let only_mark = self
            .patterns
            .iter()
            .enumerate()
            .all(|(slot, pattern)| pattern.is_none() || slot == CON_MARK);
        (con_mark.is_some() || self.con_id.is_some())
            && only_mark
            && self.urgent.is_none()
            && !self.floating
            && !self.tiling
            && self.pid.is_none()
            && con_mark
                .is_none_or(|pattern| marks.iter().any(|mark| pattern.matches(Some(mark), None)))
            && self
                .con_id
                .is_none_or(|wanted| wanted.resolve(focus) == con_id)
    }

    /// Parse a criteria block, compiling every pattern in it once.
    ///
    /// `con_id=__focused__` is kept unresolved and counts as a value here:
    /// whether it leaves the block empty depends on the focus at the time the
    /// command runs, which [`Self::is_empty_with`] answers.
    pub fn parse(raw: &str) -> Result<Self, CriteriaError> {
        Self::parse_inner(raw).map_err(|refusal| CriteriaError {
            sway_accepts: refusal.x11_only && Self::sway_accepts_x11_only(raw),
            message: refusal.message,
        })
    }

    fn parse_inner(raw: &str) -> Result<Self, Refusal> {
        let body = raw
            .strip_prefix('[')
            .and_then(|value| value.strip_suffix(']'))
            .ok_or_else(|| "No criteria".to_owned())?;
        let mut criteria = Self {
            raw: raw.to_owned(),
            ..Self::default()
        };
        for (name, value) in parse_pairs(body)? {
            criteria.apply_pair(&name, value.as_deref())?;
        }
        if criteria.is_empty_with(Some(u64::MAX)) {
            return Err("Criteria is empty".into());
        }
        Ok(criteria)
    }

    /// Pin `con_id=__focused__` to the container focused now.
    ///
    /// Sway resolves it while parsing (`sway/sway/criteria.c:682-690`), so a
    /// rule it stores keeps the id the focus had when the rule was made. A
    /// command is parsed where it runs, so it leaves this unresolved and
    /// reads the focus at match time instead.
    pub fn pin_focused_con_id(&mut self, focused_con_id: Option<u64>) {
        if self.con_id == Some(ConId::Focused) {
            self.con_id = Some(ConId::Id(focused_con_id.unwrap_or(0)));
        }
    }

    /// Check criteria syntax without keeping the result.
    pub fn validate(raw: &str) -> Result<(), CriteriaError> {
        Self::parse(raw).map(drop)
    }

    /// Whether sway accepts `raw`, criteria swayward refuses for an X11-only
    /// token. Sway requires that token's value (`sway/criteria.c:635-642`),
    /// compiles a class, instance or window_role pattern and reads `id` as a
    /// number (`sway/criteria.c:673-691`); every other token is checked as
    /// [`Self::validate`] checks it.
    fn sway_accepts_x11_only(raw: &str) -> bool {
        let Some(pairs) = raw
            .strip_prefix('[')
            .and_then(|value| value.strip_suffix(']'))
            .and_then(|body| parse_pairs(body).ok())
        else {
            return false;
        };
        let mut criteria = Self::default();
        let mut x11 = false;
        for (name, value) in &pairs {
            let value = value.as_deref();
            let accepted = match name.as_str() {
                "class" | "instance" | "window_role" => {
                    x11 = true;
                    required(name, value).and_then(Pattern::parse).is_ok()
                }
                "id" => match required(name, value).and_then(|value| number::<u64>(name, value)) {
                    Ok(id) => {
                        x11 |= id != 0;
                        true
                    }
                    Err(_) => false,
                },
                "window_type" => {
                    x11 = true;
                    required(name, value).is_ok()
                }
                _ => criteria.apply_pair(name, value).is_ok(),
            };
            if !accepted {
                return false;
            }
        }
        x11 || !criteria.is_empty_with(Some(u64::MAX))
    }

    /// Sway's `criteria_is_empty` (`sway/criteria.c:19-42`) tests the parsed
    /// fields, not the tokens, so a zero `con_id` or `pid` counts as absent.
    /// `con_id=__focused__` with nothing focused resolves to 0 and is empty,
    /// which is why the focused container id is needed to answer this.
    pub fn is_empty_with(&self, focused_con_id: Option<u64>) -> bool {
        let focus = Focus {
            con_id: focused_con_id,
            ..Default::default()
        };
        self.patterns.iter().all(Option::is_none)
            && !self.all
            && self.con_id.is_none_or(|id| id.resolve(&focus) == 0)
            && !self.floating
            && !self.tiling
            && self.urgent.is_none()
            && self.pid.is_none_or(|pid| pid == 0)
    }

    fn apply_pair(&mut self, name: &str, value: Option<&str>) -> Result<(), Refusal> {
        if let Some(slot) = field_index(name).and_then(|slot| self.patterns.get_mut(slot)) {
            *slot = Some(required(name, value).and_then(Pattern::parse)?);
            return Ok(());
        }
        match name {
            "all" => self.all = true,
            "floating" => self.floating = true,
            "tiling" => self.tiling = true,
            name @ ("class" | "instance" | "window_role" | "id" | "window_type") => {
                return Err(Refusal::x11_only(name))
            }
            "con_id" => {
                let value = required(name, value)?;
                self.con_id = Some(if value == "__focused__" {
                    ConId::Focused
                } else {
                    ConId::Id(value.parse().map_err(|_| {
                        "The value for 'con_id' should be '__focused__' or numeric".to_owned()
                    })?)
                });
            }
            "pid" => self.pid = Some(number::<u32>(name, required(name, value)?)?),
            "urgent" => {
                self.urgent = Some(match required(name, value)? {
                    "latest" | "newest" | "last" | "recent" => Urgent::Latest,
                    "oldest" | "first" => Urgent::Oldest,
                    _ => return Err("The value for 'urgent' must be 'first', 'last', 'latest', 'newest', 'oldest' or 'recent'".into()),
                });
            }
            _ => return Err(format!("Token '{name}' is not recognized").into()),
        }
        Ok(())
    }

    pub fn matches(&self, window: &WindowInfo<'_>, focus: &Focus<'_>) -> bool {
        let patterns = self
            .patterns
            .iter()
            .zip(FIELDS.iter())
            .all(|(pattern, field)| {
                let Some(pattern) = pattern else { return true };
                match field.source {
                    Source::View => {
                        pattern.matches((field.value)(window), (field.value)(&focus.view))
                    }
                    Source::Metadata => (field.value)(window).is_some_and(|value| {
                        pattern.matches(Some(value), (field.value)(&focus.view))
                    }),
                    Source::Marks => window
                        .marks
                        .iter()
                        .any(|mark| pattern.matches(Some(mark), None)),
                }
            });
        patterns
            && self
                .con_id
                .is_none_or(|wanted| wanted.resolve(focus) == window.con_id)
            && (!self.floating || window.floating)
            && (!self.tiling || !window.floating)
            && self.urgent.is_none_or(|_| window.urgent_since.is_some())
            && self.pid.is_none_or(|pid| Some(pid) == window.pid)
    }
}

fn required<'a>(name: &str, value: Option<&'a str>) -> Result<&'a str, String> {
    value.ok_or_else(|| format!("Token '{name}' requires a value"))
}

fn number<T: FromStr>(name: &str, value: &str) -> Result<T, String> {
    value
        .parse()
        .map_err(|_| format!("The value for '{name}' should be numeric"))
}

struct CriteriaLexer<'a> {
    input: &'a str,
    chars: std::iter::Peekable<std::str::CharIndices<'a>>,
}

impl<'a> CriteriaLexer<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            input,
            chars: input.char_indices().peekable(),
        }
    }

    fn skip_whitespace(&mut self) {
        while self.chars.peek().is_some_and(|(_, ch)| ch.is_whitespace()) {
            self.chars.next();
        }
    }

    fn next_name(&mut self) -> Result<Option<String>, String> {
        self.skip_whitespace();
        let Some((start, _)) = self.chars.peek().copied() else {
            return Ok(None);
        };
        while self
            .chars
            .peek()
            .is_some_and(|(_, ch)| ch.is_ascii_lowercase() || *ch == '_')
        {
            self.chars.next();
        }
        let end = self
            .chars
            .peek()
            .map_or(self.input.len(), |(index, _)| *index);
        if end == start {
            return Err("Invalid criteria token".into());
        }
        self.input
            .get(start..end)
            .map(|token| Some(token.to_owned()))
            .ok_or_else(|| "Invalid criteria token".into())
    }

    fn next_value(&mut self) -> Result<Option<String>, String> {
        self.skip_whitespace();
        if !self.chars.peek().is_some_and(|(_, ch)| *ch == '=') {
            return Ok(None);
        }
        self.chars.next();
        self.skip_whitespace();

        let quoted = self.chars.peek().is_some_and(|(_, ch)| *ch == '"');
        if quoted {
            self.chars.next();
        }
        let mut value = String::new();
        loop {
            let Some((_, ch)) = self.chars.next() else {
                if quoted {
                    return Err("Quote mismatch in criteria".into());
                }
                break;
            };
            // Sway removes a backslash only before a double quote and keeps
            // every other one (`sway/criteria.c:753-771`).
            if ch == '\\' {
                if self.chars.peek().is_some_and(|(_, next)| *next == '"') {
                    self.chars.next();
                    value.push('"');
                } else {
                    value.push('\\');
                }
            } else if (quoted && ch == '"') || (!quoted && ch.is_whitespace()) {
                break;
            } else {
                value.push(ch);
            }
        }
        Ok(Some(value))
    }
}

fn parse_pairs(input: &str) -> Result<Vec<(String, Option<String>)>, String> {
    let mut lexer = CriteriaLexer::new(input);
    let mut pairs = Vec::new();
    while let Some(name) = lexer.next_name()? {
        pairs.push((name, lexer.next_value()?));
    }
    Ok(pairs)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Which refusals sway may still accept is a property of the token, so
    /// it is recorded where the refusal is built. Nothing reads it back out
    /// of the message, which no token's value can be made to start with.
    #[test]
    fn only_the_x11_tokens_are_refused_as_criteria_sway_has() {
        let mut criteria = Criteria::default();
        for name in ["class", "instance", "window_role", "id", "window_type"] {
            assert_eq!(
                criteria.apply_pair(name, Some("x")),
                Err(Refusal::x11_only(name)),
                "{name}"
            );
        }
        for (name, value) in [
            ("bogus", Some("x")),
            ("title", None),
            ("title", Some("[")),
            ("con_id", Some("x")),
            ("pid", Some("x")),
            ("urgent", Some("sometimes")),
        ] {
            let refusal = criteria.apply_pair(name, value).unwrap_err();
            assert!(!refusal.x11_only, "{name}: {}", refusal.message);
        }
        // The classification travels to the reply the parser builds.
        assert!(Criteria::parse(r#"[class="Firefox"]"#)
            .unwrap_err()
            .sway_accepts());
        assert!(!Criteria::parse("[class]").unwrap_err().sway_accepts());
        assert!(!Criteria::parse(r#"[bogus="x"]"#)
            .unwrap_err()
            .sway_accepts());
    }

    #[test]
    fn regex_compile_errors_match_sways_pcre2_message() {
        assert_eq!(
            Criteria::parse(r#"[app_id="["]"#).unwrap_err().message(),
            "Regex compilation for '[' failed: missing terminating ] for character class"
        );
    }

    #[test]
    fn pcre2_lookaround_pattern_matches() {
        let criteria = Criteria::parse(r#"[title="^(?!Firefox).*$"]"#).unwrap();
        let matching = WindowInfo {
            title: Some("Alacritty"),
            ..Default::default()
        };
        let excluded = WindowInfo {
            title: Some("Firefox"),
            ..Default::default()
        };

        assert!(criteria.matches(&matching, &Focus::default()));
        assert!(!criteria.matches(&excluded, &Focus::default()));
    }

    #[test]
    fn criteria_unescaping_only_removes_a_backslash_before_a_quote() {
        assert_eq!(
            parse_pairs(r#"title=foo\ app_id=bar"#).unwrap(),
            vec![
                ("title".into(), Some(r#"foo\"#.into())),
                ("app_id".into(), Some("bar".into())),
            ]
        );
        assert_eq!(
            parse_pairs(r#"title=foo\"bar app_id=^org\.example$"#).unwrap(),
            vec![
                ("title".into(), Some(r#"foo"bar"#.into())),
                ("app_id".into(), Some(r#"^org\.example$"#.into())),
            ]
        );
    }

    #[test]
    fn quoted_regex_preserves_pcre2_escapes() {
        let criteria =
            Criteria::parse(r#"[title="^say \"hi\" \w \d+$" app_id="^org\.example\.App$"]"#)
                .unwrap();
        let matching = WindowInfo {
            title: Some("say \"hi\" ä 3"),
            app_id: Some("org.example.App"),
            ..Default::default()
        };
        let digit_escape_must_not_become_literal_d = WindowInfo {
            title: Some("say \"hi\" ä ddd"),
            app_id: Some("org.example.App"),
            ..Default::default()
        };
        let escaped_dot_must_not_become_wildcard = WindowInfo {
            title: Some("say \"hi\" ä 3"),
            app_id: Some("orgXexampleXApp"),
            ..Default::default()
        };

        assert!(criteria.matches(&matching, &Focus::default()));
        assert!(!criteria.matches(&digit_escape_must_not_become_literal_d, &Focus::default()));
        assert!(!criteria.matches(&escaped_dot_must_not_become_wildcard, &Focus::default()));
    }

    #[test]
    fn container_match_rejects_view_criteria() {
        let criteria = Criteria::parse("[con_id=42 app_id=doesnotmatch]").unwrap();

        assert!(!criteria.matches_container(42, &[], &Focus::default()));
    }

    #[test]
    fn zero_ids_leave_criteria_empty_like_sway() {
        for raw in ["[con_id=0]", "[pid=0]"] {
            assert_eq!(
                Criteria::parse(raw).unwrap_err().message(),
                "Criteria is empty",
                "{raw}"
            );
        }
        // `con_id=__focused__` is parsed unresolved, so whether it is empty
        // is answered with the focus the command runs under.
        let focused = Criteria::parse("[con_id=__focused__]").unwrap();
        assert!(focused.is_empty_with(None));
        assert!(!focused.is_empty_with(Some(7)));
        assert!(Criteria::validate("[con_id=__focused__]").is_ok());
    }

    #[test]
    fn focused_con_id_resolves_against_the_seat_at_match_time() {
        let criteria = Criteria::parse("[con_id=__focused__]").unwrap();
        let window = WindowInfo {
            con_id: 7,
            ..Default::default()
        };
        assert!(criteria.matches(
            &window,
            &Focus {
                con_id: Some(7),
                ..Default::default()
            }
        ));
        assert!(!criteria.matches(
            &window,
            &Focus {
                con_id: Some(8),
                ..Default::default()
            }
        ));
    }

    #[test]
    fn a_stored_rule_pins_the_focus_it_was_made_under() {
        let mut criteria = Criteria::parse("[con_id=__focused__]").unwrap();
        criteria.pin_focused_con_id(Some(7));
        let window = WindowInfo {
            con_id: 7,
            ..Default::default()
        };
        // A later focus change no longer moves what the rule matches.
        assert!(criteria.matches(
            &window,
            &Focus {
                con_id: Some(8),
                ..Default::default()
            }
        ));
        assert!(!criteria.is_empty_with(None));
    }

    #[test]
    fn criteria_keep_their_text_as_their_identity() {
        let criteria = Criteria::parse(r#"[app_id="^foot$"]"#).unwrap();
        assert_eq!(criteria.raw(), r#"[app_id="^foot$"]"#);
        assert_eq!(criteria.to_string(), r#"[app_id="^foot$"]"#);
        assert_eq!(criteria, Criteria::parse(r#"[app_id="^foot$"]"#).unwrap());
        assert_ne!(criteria, Criteria::parse(r#"[app_id="^foot"]"#).unwrap());
    }

    #[test]
    fn numeric_criteria_errors_match_sway_verbatim() {
        assert_eq!(
            Criteria::parse("[con_id=nope]").unwrap_err().message(),
            "The value for 'con_id' should be '__focused__' or numeric"
        );
        assert_eq!(
            Criteria::parse("[pid=nope]").unwrap_err().message(),
            "The value for 'pid' should be numeric"
        );
    }

    #[test]
    fn valued_flag_criteria_keep_sways_presence_only_semantics() {
        let tiled = WindowInfo::default();
        let floating = WindowInfo {
            floating: true,
            ..Default::default()
        };
        let focused = Focus::default();

        let all = Criteria::parse("[all=ignored]").unwrap();
        assert!(all.matches(&tiled, &focused));
        assert!(all.matches(&floating, &focused));

        let floating_only = Criteria::parse("[floating=ignored]").unwrap();
        assert!(floating_only.matches(&floating, &focused));
        assert!(!floating_only.matches(&tiled, &focused));

        let tiling_only = Criteria::parse("[tiling=ignored]").unwrap();
        assert!(tiling_only.matches(&tiled, &focused));
        assert!(!tiling_only.matches(&floating, &focused));
    }

    #[test]
    fn focused_patterns_are_case_sensitive_like_sway() {
        let criteria = Criteria::parse(
            r#"[title="__focused__" app_id="__focused__" shell="__focused__" workspace="__focused__"]"#,
        )
        .unwrap();
        let focused = Focus {
            view: WindowInfo {
                title: Some("Editor"),
                app_id: Some("org.example.Editor"),
                shell: Some("xdg_shell"),
                workspace: Some("Main"),
                ..Default::default()
            },
            con_id: None,
        };
        let matching = WindowInfo {
            title: Some("Editor"),
            app_id: Some("org.example.Editor"),
            shell: Some("xdg_shell"),
            workspace: Some("Main"),
            ..Default::default()
        };
        let wrong_case = WindowInfo {
            title: Some("editor"),
            ..matching
        };

        assert!(criteria.matches(&matching, &focused));
        assert!(!criteria.matches(&wrong_case, &focused));
    }

    #[test]
    fn absent_optional_metadata_does_not_match_an_empty_regex() {
        for name in [
            "sandbox_engine",
            "sandbox_app_id",
            "sandbox_instance_id",
            "tag",
        ] {
            let criteria = Criteria::parse(&format!(r#"[{name}="^$"]"#)).unwrap();
            assert!(
                !criteria.matches(&WindowInfo::default(), &Focus::default()),
                "{name}"
            );
        }
    }

    #[test]
    fn x11_only_criteria_fail_loud() {
        for name in ["class", "instance", "id", "window_role", "window_type"] {
            assert_eq!(
                Criteria::parse(&format!("[{name}=value]"))
                    .unwrap_err()
                    .message(),
                format!("X11-only criterion '{name}' is unsupported")
            );
        }
    }

    // `absent_tag_does_not_match_an_empty_regex` is the `tag` row of
    // `absent_optional_metadata_does_not_match_an_empty_regex` above.
    // `focused_tag_is_case_sensitive` below is a different contract and stays
    // on its own.
    #[test]
    fn focused_tag_is_case_sensitive() {
        let criteria = Criteria::parse(r#"[tag="__focused__"]"#).unwrap();
        let focused = Focus {
            view: WindowInfo {
                tag: Some("Editor"),
                ..Default::default()
            },
            con_id: None,
        };
        assert!(criteria.matches(&focused.view, &focused));
        assert!(!criteria.matches(
            &WindowInfo {
                tag: Some("editor"),
                ..Default::default()
            },
            &focused,
        ));
    }

    #[test]
    fn regex_and_focused_patterns_match() {
        let criteria = Criteria::parse(r#"[app_id="^fire" title="__focused__" floating]"#).unwrap();
        let focused = Focus {
            view: WindowInfo {
                title: Some("Editor"),
                ..Default::default()
            },
            con_id: None,
        };
        let window = WindowInfo {
            app_id: Some("firefox"),
            title: Some("Editor"),
            floating: true,
            ..Default::default()
        };
        assert!(criteria.matches(&window, &focused));
    }
}
