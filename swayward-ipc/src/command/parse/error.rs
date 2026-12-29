//! Parser rejections that carry the reply kind sway's handler gives them.
//!
//! Sway's handlers do not all report bad arguments the same way. Most return
//! CMD_INVALID, which stops a command list, but some return CMD_FAILURE, and a
//! few check for a focused container before they look at their arguments. A
//! further group is refused by swayward although sway accepts it, which is a
//! gap rather than a mistake in the command.
//!
//! Each of those is a property of the handler the parser is standing in for,
//! so it is recorded where the rejection is built. Nothing downstream reads
//! the message text to classify a rejection.

use super::FocusedNode;
use crate::CommandOutcome;

/// The reply kind of a sway handler result: CMD_INVALID or CMD_FAILURE.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ErrorKind {
    Invalid,
    Failure,
}

/// A parser rejection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ParseError {
    message: String,
    kind: ErrorKind,
    /// What sway's handler answers instead when the focused node is less
    /// than it needs, for handlers that check focus before their arguments.
    without_view: Option<(FocusedNode, &'static str, ErrorKind)>,
    /// Whether sway accepts what this refuses, making it a swayward gap.
    unimplemented: bool,
    /// Whether this refuses the command name itself, which sway never
    /// substitutes a variable into.
    unknown_command: bool,
}

impl ParseError {
    /// A CMD_INVALID rejection, the kind most sway handlers give.
    pub(super) fn invalid(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            kind: ErrorKind::Invalid,
            without_view: None,
            unimplemented: false,
            unknown_command: false,
        }
    }

    /// A CMD_FAILURE rejection, which does not stop the rest of a command
    /// list.
    pub(super) fn failure(message: impl Into<String>) -> Self {
        Self {
            kind: ErrorKind::Failure,
            ..Self::invalid(message)
        }
    }

    /// A rejection of something sway accepts: a gap in swayward, not a
    /// mistake in the command.
    pub(super) fn unimplemented(message: impl Into<String>) -> Self {
        Self {
            unimplemented: true,
            ..Self::invalid(message)
        }
    }

    /// A refusal of the command name itself. Sway never substitutes a
    /// variable into argv[0], so such a command is refused whatever is set.
    pub(super) fn unknown_command(message: impl Into<String>) -> Self {
        Self {
            unknown_command: true,
            ..Self::invalid(message)
        }
    }

    /// Mark this a swayward gap when `unimplemented`, which the caller
    /// decides from the arguments sway's handler would have accepted.
    pub(super) fn unimplemented_when(mut self, unimplemented: bool) -> Self {
        self.unimplemented = unimplemented;
        self
    }

    #[cfg(test)]
    pub(super) fn into_message(self) -> String {
        self.message
    }

    /// Answer `message` of `kind` instead when no view is focused, because
    /// sway's handler checks `container->view` before it parses arguments.
    pub(super) fn unless_view(mut self, message: &'static str, kind: ErrorKind) -> Self {
        self.without_view = Some((FocusedNode::View, message, kind));
        self
    }

    /// Answer `message` of `kind` instead when no container is focused,
    /// because sway's handler checks for one before it parses arguments.
    pub(super) fn unless_container(mut self, message: &'static str, kind: ErrorKind) -> Self {
        self.without_view = Some((FocusedNode::Container, message, kind));
        self
    }

    pub(super) fn into_failure_reply(self) -> ParseFailure {
        ParseFailure {
            outcome: outcome(self.message, self.kind),
            without: self
                .without_view
                .map(|(needed, message, kind)| (needed, outcome(message.to_owned(), kind))),
            unimplemented: self.unimplemented,
            references_variable: false,
            unknown_command: self.unknown_command,
        }
    }
}

fn outcome(message: String, kind: ErrorKind) -> CommandOutcome {
    CommandOutcome {
        success: false,
        error: Some(message),
        parse_error: Some(kind == ErrorKind::Invalid),
    }
}

/// A rejected command whose reply may depend on what is focused when it
/// runs. Sway resolves the handler context per command, after earlier
/// commands in the list have run (`sway/sway/commands.c:288-293`), so the
/// choice is made at execution time, not at parse time.
#[derive(Debug, Clone, PartialEq)]
pub struct ParseFailure {
    outcome: CommandOutcome,
    without: Option<(FocusedNode, CommandOutcome)>,
    unimplemented: bool,
    references_variable: bool,
    unknown_command: bool,
}

impl ParseFailure {
    pub fn is_unimplemented(&self) -> bool {
        self.unimplemented
    }

    /// Whether the command name itself was refused, which no variable can
    /// change.
    pub(super) fn is_unknown_command(&self) -> bool {
        self.unknown_command
    }

    /// Whether the rejected command reads a variable, so the same text may
    /// be accepted once a variable is set at run time.
    pub fn references_variable(&self) -> bool {
        self.references_variable
    }

    pub(super) fn with_variable_reference(mut self, references_variable: bool) -> Self {
        self.references_variable = references_variable;
        self
    }

    /// The reply sway gives with `focused` in the handler context.
    pub fn resolve(self, focused: FocusedNode) -> CommandOutcome {
        match self.without {
            Some((needed, outcome)) if focused < needed => outcome,
            _ => self.outcome,
        }
    }
}

impl From<CommandOutcome> for ParseFailure {
    fn from(outcome: CommandOutcome) -> Self {
        Self {
            outcome,
            without: None,
            unimplemented: false,
            references_variable: false,
            unknown_command: false,
        }
    }
}

impl From<String> for ParseError {
    fn from(message: String) -> Self {
        Self::invalid(message)
    }
}

impl From<&str> for ParseError {
    fn from(message: &str) -> Self {
        Self::invalid(message)
    }
}
