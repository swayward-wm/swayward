use super::*;

/// Sway's bind arity errors: one before options are stripped, one after.
fn require_bind_args(
    name: &str,
    minimum: usize,
    got: usize,
    after_options: bool,
) -> Result<(), ParseError> {
    if got >= minimum {
        return Ok(());
    }
    Err(if after_options {
        format!(
            "Invalid {name} command (expected at least {minimum} non-option arguments, got {got})"
        )
    } else {
        arity_error(got, name, Expected::AtLeast(minimum))
    }
    .into())
}

pub(super) fn parse_switch_bind_command(
    args: &[&str],
    unbind: bool,
) -> Result<Command, ParseError> {
    let name = if unbind { "unbindswitch" } else { "bindswitch" };
    let minimum = if unbind { 1 } else { 2 };
    require_bind_args(name, minimum, args.len(), false)?;
    let mut locked = false;
    let mut index = 0;
    while let Some(option) = args.get(index).filter(|arg| arg.starts_with("--")) {
        match *option {
            "--locked" => locked = true,
            "--no-warn" => {}
            // `--reload` is not part of switch-binding identity, so sway's
            // unbind accepts and ignores it. Adding such a binding would
            // require replaying tracked switch state during reload.
            "--reload" if unbind => {}
            "--reload" => return Err(ParseError::unimplemented(BINDSWITCH_RELOAD)),
            // The key-binding options sway also accepts are not switch
            // binding options, so an unknown one here is a mistake.
            option => return Err(format!("unsupported {name} option {option}").into()),
        }
        index += 1;
    }
    let remaining = args.get(index..).unwrap_or_default();
    require_bind_args(name, minimum, remaining.len(), true)?;
    let Some((combo, command)) = remaining.split_first() else {
        return Err(format!("Invalid {name} command").into());
    };
    let combo = join_words(&[combo]);
    let Some((switch, state)) = combo.split_once(':') else {
        return if unbind {
            Ok(Command::SwitchBind {
                switch: combo,
                command: None,
                locked,
            })
        } else {
            Err(
                format!("Invalid {name} command (expected binding with the form <switch>:<state>)")
                    .into(),
            )
        };
    };
    if !matches!(switch, "lid" | "tablet") {
        return Err(format!(
            "Invalid {name} command (expected switch binding: unknown switch {switch})"
        )
        .into());
    }
    if !matches!(state, "on" | "off" | "toggle") {
        return Err(format!(
            "Invalid {name} command (expected switch state: unknown state {state})"
        )
        .into());
    }
    Ok(Command::SwitchBind {
        switch: combo,
        command: (!unbind).then(|| join_words(command)),
        locked,
    })
}

pub(super) fn parse_bind_command(
    args: &[&str],
    keycode: bool,
    unbind: bool,
) -> Result<Command, ParseError> {
    let name = match (keycode, unbind) {
        (false, false) => "bindsym",
        (false, true) => "unbindsym",
        (true, false) => "bindcode",
        (true, true) => "unbindcode",
    };
    let minimum = if unbind { 1 } else { 2 };
    require_bind_args(name, minimum, args.len(), false)?;

    let mut release = false;
    let mut locked = false;
    let mut inhibited = false;
    let mut no_repeat = false;
    let mut input_device = "*".to_owned();
    let mut index = 0;
    while let Some(option) = args.get(index).filter(|arg| arg.starts_with("--")) {
        match *option {
            "--release" => release = true,
            "--locked" => locked = true,
            "--inhibited" => inhibited = true,
            "--no-repeat" => no_repeat = true,
            "--no-warn" => {}
            option if option.starts_with("--input-device=") => {
                input_device = option
                    .strip_prefix("--input-device=")
                    .map(unquote)
                    .unwrap_or_default()
                    .to_owned();
            }
            // These sway forms target mouse regions or translate keysyms via
            // the live XKB keymap. The runtime command remains fail-loud until
            // those exact semantics have a backing path.
            option => return Err(bind_option(name, option)),
        }
        index += 1;
    }
    let remaining = args.get(index..).unwrap_or_default();
    require_bind_args(name, minimum, remaining.len(), true)?;
    let Some((key, command)) = remaining.split_first() else {
        return Err(format!("Invalid {name} command").into());
    };
    Ok(Command::Bind {
        key: join_words(&[key]),
        command: (!unbind).then(|| join_words(command)),
        keycode,
        release,
        locked,
        inhibited,
        no_repeat,
        input_device,
    })
}

pub(super) fn parse_mode(args: &[&str]) -> Result<Command, ParseError> {
    let (pango_markup, args) = match args {
        [flag, rest @ ..] if *flag == "--pango_markup" => (true, rest),
        _ => (false, args),
    };
    let Some((name, subcommand)) = args.split_first() else {
        return Err(if pango_markup {
            "Mode name is missing"
        } else {
            "Expected 'mode <name>'"
        }
        .into());
    };
    let name = join_words(&[name]);
    // The nested word is one of sway's `mode_handlers`, dispatched through
    // the same table entry as at the top level.
    let subcommand = match subcommand.split_first() {
        None => None,
        Some((subcommand, rest)) => Some(Box::new(parse_mode_subcommand(subcommand, rest)?)),
    };
    Ok(Command::Mode {
        name,
        pango_markup,
        subcommand,
    })
}

pub(super) fn parse_set(args: &[&str]) -> Result<Command, ParseError> {
    checkarg(args.len(), "set", Expected::AtLeast(2))?;
    let [name, value @ ..] = args else {
        return Err(arity_error(0, "set", Expected::AtLeast(2)).into());
    };
    if !name.starts_with('$') {
        return Err(format!("variable '{name}' must start with $").into());
    }
    Ok(Command::Set {
        name: (*name).to_owned(),
        value: join_words(value),
    })
}
