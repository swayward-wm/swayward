use std::rc::Rc;

use super::ast::*;
use super::lexer::*;
use super::values::*;
use super::variables::*;
use crate::criteria::Criteria;
use crate::CommandOutcome;

mod arity;
mod bar;
mod bindings;
mod error;
mod move_resize;
mod output;
mod rules;
mod settings;
mod spec;
mod unimplemented;
mod workspace;

use arity::*;
use bar::*;
use bindings::*;
pub use error::ParseFailure;
use error::{ErrorKind, ParseError};
use move_resize::*;
#[cfg(test)]
use move_resize::{FOCUS_USAGE, LAYOUT_USAGE, MOVE_USAGE};
use output::*;
use rules::*;
pub use settings::strtol;
use settings::*;
use spec::{parse_mode_subcommand, Args};
use unimplemented::*;
use workspace::*;

/// Parse a command list with no variables defined.
/// Parse failures are resolved as if a view were focused, and the list ends
/// after the first CMD_INVALID, as sway's does.
pub fn parse(input: &str) -> Vec<Result<ParsedCommand, CommandOutcome>> {
    parse_iter(input).collect()
}

/// [`parse`], lazily: commands after the first CMD_INVALID are neither split
/// nor parsed.
pub fn parse_iter(input: &str) -> impl Iterator<Item = Result<ParsedCommand, CommandOutcome>> + '_ {
    let mut parsed = parse_with_variables_iter(input, &[]);
    let mut stopped = false;
    std::iter::from_fn(move || {
        if stopped {
            return None;
        }
        let result = parsed
            .next()?
            .map_err(|failure| failure.resolve(FocusedNode::View));
        stopped = matches!(&result, Err(outcome) if outcome.parse_error == Some(true));
        Some(result)
    })
}

/// Parse commands after applying sway's runtime variable substitution.
///
/// Command-list splitting and criteria extraction happen first, exactly as in
/// sway's `execute_command`; substitution then applies to each already-split
/// argument before handler dispatch (`sway/sway/commands.c:230-285`). Because
/// the list is already split, a semicolon or comma inside a variable value
/// remains data and cannot inject another command.
///
/// A few sway handlers check for a container or a view before they look at
/// their arguments, so without one their bad arguments get the handler's
/// precondition error instead. A [`ParseFailure`] keeps both replies until
/// the caller resolves it against the focus at the time the command runs.
/// Every command is returned, including those after a failure: the caller
/// stops the list at the first reply that resolves to CMD_INVALID.
pub fn parse_with_variables(
    input: &str,
    variables: &[(String, String)],
) -> Vec<Result<ParsedCommand, ParseFailure>> {
    parse_with_variables_iter(input, variables).collect()
}

/// [`parse_with_variables`], lazily: each command is split and parsed only
/// when the iterator reaches it, so a caller that stops at the first
/// CMD_INVALID leaves the rest of the list untouched. The iterator owns its
/// copy of `variables`, so it borrows only `input` and the caller may change
/// the variable table between commands.
pub fn parse_with_variables_iter<'a>(
    input: &'a str,
    variables: &[(String, String)],
) -> impl Iterator<Item = Result<ParsedCommand, ParseFailure>> + use<'a> {
    parse_with_shared_variables_iter(input, Rc::new(variables.to_vec()))
}

/// [`parse_with_variables_iter`] with a shared snapshot of the variable table.
/// Read-only parsing reuses the snapshot; an unscoped `set` updates only the
/// iterator's private copy for later commands in the same list.
pub fn parse_with_shared_variables_iter<'a>(
    input: &'a str,
    mut variables: Rc<Vec<(String, String)>>,
) -> impl Iterator<Item = Result<ParsedCommand, ParseFailure>> + use<'a> {
    let mut commands = split_commands_iter(input);
    let mut criteria = None;
    let mut criteria_allowed = true;
    // Set by a criteria block until a command carries it, so a rejected
    // command cannot hide from dispatch that the block changed.
    let mut criteria_start = false;
    let mut done = false;
    std::iter::from_fn(move || {
        if done {
            return None;
        }
        for (text, delimiter) in commands.by_ref() {
            let mut text = text.trim();
            if text.is_empty() {
                if matches!(delimiter, Some(';') | Some('\0')) {
                    criteria = None;
                    criteria_start = false;
                }
                criteria_allowed = delimiter != Some(',');
                continue;
            }

            if criteria_allowed {
                match take_criteria(text) {
                    Ok(Some((parsed, tail))) => {
                        criteria = Some(parsed);
                        criteria_start = true;
                        text = tail;
                    }
                    Ok(None) => {}
                    Err(error) => {
                        done = true;
                        return Some(Err(error.into_failure_reply()));
                    }
                }
            }

            let parsed = if text
                .split_ascii_whitespace()
                .next()
                .is_some_and(|name| name.eq_ignore_ascii_case("nop"))
            {
                // Sway's nop handler ignores its raw tail, including malformed
                // quoting, instead of asking the generic argument parser to
                // tokenize it (`sway/sway/commands/nop.c`).
                Ok(Command::Nop)
            } else if let Some(name) = quoted_command_name(text) {
                // Sway strips quotes from argv[1..] only and looks argv[0] up
                // verbatim, so a quoted name matches no handler
                // (`sway/sway/commands.c:264-277`).
                Err(ParseError::unknown_command(format!(
                    "Unknown/invalid command '{name}'"
                )))
            } else if variables.is_empty() {
                // With no variables, parse the raw text: `exec`, `for_window` and
                // similar parsers consume their unexpanded tail, which a
                // reconstructed argv would requote.
                parse_args(&argv(text), text)
            } else {
                parse_one_with_variables(text, &variables)
            };
            let result = match parsed {
                Ok(command) => {
                    // Sway executes the list sequentially, so an unscoped set at
                    // the front of one IPC payload affects commands later in that
                    // same payload. Carry it through the parse for those later
                    // segments; execution writes the compositor-global table.
                    if criteria.is_none() {
                        carry_set(&command, &mut variables);
                    }
                    Ok(ParsedCommand {
                        command,
                        criteria: criteria.clone(),
                        criteria_start: std::mem::take(&mut criteria_start),
                    })
                }
                // Whether the list continues depends on the reply, which may
                // depend on the focus earlier commands leave behind, so the
                // caller decides once it has resolved it. Sway stops only on
                // CMD_INVALID (`sway/sway/commands.c:295-299`).
                Err(error) => {
                    // Sway never substitutes the command name, so an unknown one
                    // is refused whatever variables are set.
                    let failure = error.into_failure_reply();
                    let references_variable =
                        !failure.is_unknown_command() && references_variable(text);
                    Err(failure.with_variable_reference(references_variable))
                }
            };
            if matches!(delimiter, Some(';') | Some('\0')) {
                criteria = None;
                criteria_start = false;
            }
            criteria_allowed = delimiter != Some(',');
            return Some(result);
        }
        done = true;
        None
    })
}

/// Split a leading `[criteria]` off a command, parsing it. Returns `None`
/// when the command does not start with criteria.
///
/// The block is parsed here, once, and the compiled patterns travel with the
/// command: sway splits criteria off before variable substitution
/// (`sway/sway/commands.c:230-262`), so the text cannot change later.
fn take_criteria(text: &str) -> Result<Option<(Criteria, &str)>, ParseError> {
    if !text.starts_with('[') {
        return Ok(None);
    }
    match criteria_end(text).and_then(|end| text.split_at_checked(end + ']'.len_utf8())) {
        Some((raw, tail)) => Ok(Some((parse_criteria(raw)?, tail.trim_start()))),
        None => Err(unclosed_criteria_error(text)),
    }
}

/// Parse a criteria block, recording that sway accepts what swayward refuses
/// for an X11-only criterion.
fn parse_criteria(raw: &str) -> Result<Criteria, ParseError> {
    Criteria::parse(raw).map_err(|error| {
        ParseError::invalid(error.message()).unimplemented_when(error.sway_accepts())
    })
}

/// Sway's error for criteria with no closing bracket. Its parser reports a
/// more specific token or quote error before it notices the bracket.
fn unclosed_criteria_error(text: &str) -> ParseError {
    match Criteria::validate(&format!("{text}]")) {
        Err(error) => ParseError::invalid(error.into_message()),
        Ok(()) => ParseError::invalid("No closing brace found in criteria"),
    }
}

/// Record an unscoped `set`, bare or inside `mode`, for later commands in the
/// same list.
fn carry_set(command: &Command, variables: &mut Rc<Vec<(String, String)>>) {
    let set = match command {
        Command::Set { name, value } => Some((name, value)),
        Command::Mode {
            subcommand: Some(subcommand),
            ..
        } => match subcommand.as_ref() {
            Command::Set { name, value } => Some((name, value)),
            _ => None,
        },
        _ => None,
    };
    if let Some((name, value)) = set {
        set_variable(Rc::make_mut(variables), name.clone(), value.clone());
    }
}

/// Expand all command arguments except the name being defined by `set`.
/// Sway starts at argv[1] normally and argv[2] for `set`
/// (`sway/sway/commands.c:283-285`).
fn parse_one_with_variables(
    input: &str,
    variables: &[(String, String)],
) -> Result<Command, ParseError> {
    // Sway keeps the quotes on `exec` and `exec_always` arguments, expands
    // each raw token and joins them with single spaces for `sh -c`
    // (`sway/sway/commands.c:265-285`, `sway/sway/commands/exec_always.c:40-44`).
    // Unquoting first would turn `sh -c 'sleep 300'` into `sh -c sleep 300`.
    // The comparison is case-sensitive, as sway's `strcmp` is.
    //
    // The rule commands read their raw tail too, criteria block included, so
    // they expand the same way and mean what they do with no variable set.
    let raw = sway_split_args(input);
    if let [name, args @ ..] = raw.as_slice() {
        if matches!(*name, "exec" | "exec_always")
            || ["for_window", "assign", "no_focus"]
                .iter()
                .any(|rule| name.eq_ignore_ascii_case(rule))
        {
            let joined = std::iter::once((*name).to_owned())
                .chain(args.iter().map(|arg| expand_variables(arg, variables)))
                .collect::<Vec<_>>()
                .join(" ");
            return parse_args(&argv(&joined), &joined);
        }
    }
    let words = argv(input);
    let skip = if words
        .first()
        .is_some_and(|word| word.eq_ignore_ascii_case("set"))
    {
        2
    } else {
        1
    };
    let expanded = words
        .into_iter()
        .enumerate()
        .map(|(index, word)| {
            if index < skip {
                word.to_owned()
            } else {
                expand_variables(&word, variables)
            }
        })
        .collect::<Vec<_>>();
    let args = expanded.iter().map(String::as_str).collect::<Vec<_>>();
    let expanded_input = expanded.join(" ");
    parse_words(&args, &expanded_input)
}

pub fn parse_error(error: impl Into<String>) -> CommandOutcome {
    CommandOutcome {
        success: false,
        error: Some(error.into()),
        parse_error: Some(true),
    }
}

#[cfg(test)]
fn parse_one(input: &str) -> Result<Command, String> {
    parse_args(&argv(input), input).map_err(ParseError::into_message)
}

/// The arguments a command's handler reads. `mode` keeps its own quoting,
/// compared case-sensitively as sway's `strcmp` is
/// (`sway/sway/commands.c:266-268`).
fn argv(input: &str) -> Vec<String> {
    match sway_split_args(input).first() {
        Some(&"mode") => words(input),
        _ => sway_argv(input),
    }
}

fn parse_args(words: &[String], input: &str) -> Result<Command, ParseError> {
    let args = words.iter().map(String::as_str).collect::<Vec<_>>();
    parse_words(&args, input)
}

/// The raw first token when it contains a quote character.
///
/// Sway's `split_args` keeps quote characters in every token, and argv[0] is
/// never unquoted, so any quote in it makes the name unknown. Tokens split on
/// ASCII whitespace only (`sway/common/stringop.c:13,92-140`). Quoted spaces
/// stay inside the token, so `"focus left"` is one name.
fn quoted_command_name(text: &str) -> Option<&str> {
    let text = text.trim_start_matches(|c: char| c.is_ascii_whitespace());
    let mut quotes = QuoteState::default();
    let end = text
        .char_indices()
        .find(|&(_, ch)| quotes.step(ch) == QuoteStep::Bare && ch.is_ascii_whitespace())
        .map_or(text.len(), |(index, _)| index);
    let name = text.get(..end)?;
    name.contains(['"', '\'']).then_some(name)
}

/// Parse one command, as sway's `execute_command` dispatches one.
///
/// Sway looks the handler up by argv[0] case-insensitively, runs its
/// `checkarg` and then the handler itself (`sway/sway/commands.c:145-173`).
/// Which reply kind a rejection gets, and whether sway would have accepted
/// it, is recorded where the rejection is built.
fn parse_words(args: &[&str], input: &str) -> Result<Command, ParseError> {
    let Some((name, rest)) = args.split_first() else {
        return Err("expected a command".into());
    };
    let lower = name.to_ascii_lowercase();
    let args = Args {
        name,
        lower: &lower,
        rest,
        input,
    };
    match spec::lookup(&lower) {
        Some(spec) => spec.parse(&args),
        None => Err(unknown_command(&args)),
    }
}

fn one<'a>(args: &'a [&str], syntax: &str) -> Result<&'a str, ParseError> {
    if let [arg] = args {
        Ok(arg)
    } else {
        Err(format!("Expected '{syntax}'").into())
    }
}

/// Sway's `floating enable|disable|toggle`.
fn parse_floating(rest: &[&str]) -> Result<Command, ParseError> {
    match rest {
        [value] => Ok(Command::Floating(parse_boolean_toggle(value))),
        _ => Err(arity_error(rest.len(), "floating", Expected::EqualTo(1)).into()),
    }
}

/// Sway's `urgent`. `allow` and `deny` set a per-view urgency-request policy
/// swayward has no client state for (`sway/sway/commands/urgent.c`).
fn parse_urgent(rest: &[&str]) -> Result<Command, ParseError> {
    match rest {
        [value] if matches!(*value, "allow" | "deny") => {
            Err(ParseError::unimplemented(URGENT_POLICY))
        }
        [value] => Ok(Command::Urgent((*value).to_owned())),
        _ => Err(arity_error(rest.len(), "urgent", Expected::EqualTo(1)).into()),
    }
}

const INHIBIT_IDLE_USAGE: &str = "Expected `inhibit_idle focus|fullscreen|open|none|visible`";

/// `sway/sway/commands/inhibit_idle.c:13-17` checks for a view before it
/// reads its argument.
fn parse_inhibit_idle(rest: &[&str]) -> Result<Command, ParseError> {
    let mode = match rest {
        ["focus"] => InhibitIdleMode::Focus,
        ["fullscreen"] => InhibitIdleMode::Fullscreen,
        ["open"] => InhibitIdleMode::Open,
        ["none"] => InhibitIdleMode::None,
        ["visible"] => InhibitIdleMode::Visible,
        [_] => {
            return Err(ParseError::invalid(INHIBIT_IDLE_USAGE)
                .unless_view("Only views can have idle inhibitors", ErrorKind::Invalid))
        }
        _ => {
            return Err(arity_error(rest.len(), "inhibit_idle", Expected::EqualTo(1)).into());
        }
    };
    Ok(Command::InhibitIdle(mode))
}

const SHORTCUTS_INHIBITOR_USAGE: &str = "Expected `shortcuts_inhibitor enable|disable`";

/// `sway/sway/commands/shortcuts_inhibitor.c:12-19` checks for a view before
/// it reads its argument.
fn parse_shortcuts_inhibitor(rest: &[&str]) -> Result<Command, ParseError> {
    match rest {
        [value] if *value == "enable" => Ok(Command::ShortcutsInhibitor(true)),
        [value] if *value == "disable" => Ok(Command::ShortcutsInhibitor(false)),
        _ => Err(ParseError::invalid(SHORTCUTS_INHIBITOR_USAGE).unless_view(
            "Only views can have shortcuts inhibitors",
            ErrorKind::Invalid,
        )),
    }
}

fn parse_scratchpad(rest: &[&str]) -> Result<Command, ParseError> {
    match rest {
        [show] if show.eq_ignore_ascii_case("show") => Ok(Command::ScratchpadShow),
        _ => Err("Expected 'scratchpad show'".into()),
    }
}

/// Sway parses the value with `current` true, so `toggle` always clears the
/// override (`sway/sway/commands/allow_tearing.c:17`). The arity check has
/// already run; the view check runs at dispatch.
fn parse_allow_tearing(rest: &[&str]) -> Result<Command, ParseError> {
    match rest.first() {
        Some(value) => Ok(Command::AllowTearing(parse_boolean(value, true))),
        None => Err(arity_error(0, "allow_tearing", Expected::AtLeast(1)).into()),
    }
}

/// `sway/sway/commands/max_render_time.c:9-21`; the view check follows these
/// argument checks and runs at dispatch.
fn parse_max_render_time(rest: &[&str]) -> Result<Command, ParseError> {
    match rest.first() {
        None => Err("Missing max render time argument.".into()),
        Some(value) if *value == "off" => Ok(Command::MaxRenderTime(0)),
        Some(value) => match strtol_int(value) {
            Some(time) if time > 0 => Ok(Command::MaxRenderTime(time)),
            _ => Err("Invalid max render time.".into()),
        },
    }
}

fn parse_direction(value: &str) -> Option<Direction> {
    match value.to_ascii_lowercase().as_str() {
        "left" => Some(Direction::Left),
        "right" => Some(Direction::Right),
        "up" => Some(Direction::Up),
        "down" => Some(Direction::Down),
        _ => None,
    }
}

fn parse_boolean_toggle(value: &str) -> Toggle {
    if value.eq_ignore_ascii_case("toggle") {
        Toggle::Toggle
    } else if parse_boolean(value, false) {
        Toggle::Enable
    } else {
        // Sway deliberately treats every other value as false to match i3
        // (`common/util.c`, `parse_boolean`).
        Toggle::Disable
    }
}

pub fn parse_boolean(value: &str, current: bool) -> bool {
    match value.to_ascii_lowercase().as_str() {
        "1" | "yes" | "on" | "true" | "enable" | "enabled" | "active" => true,
        "toggle" => !current,
        _ => false,
    }
}

#[cfg(test)]
mod command_tests;
#[cfg(test)]
mod tests;
