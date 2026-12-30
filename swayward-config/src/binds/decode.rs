use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use knuffel::errors::DecodeError;

use super::{Action, Bind, BindIdentity, Binds, Key, MouseRegions};
use crate::utils::expect_only_children;

impl Binds {
    /// Drop the binds `part` replaces, keeping the rest in order, then append
    /// all of `part` in its own order.
    pub(crate) fn merge(&mut self, part: Self) {
        if part.0.is_empty() {
            return;
        }
        if self.0.is_empty() {
            self.0 = part.0;
            return;
        }
        let incoming: HashSet<_> = part.0.iter().map(Bind::identity_ref).collect();
        self.0
            .retain(|bind| !incoming.contains(&bind.identity_ref()));
        self.0.extend(part.0);
    }

    pub(super) fn decode_children<S: knuffel::traits::ErrorSpan>(
        node: &knuffel::ast::SpannedNode<S>,
        ctx: &mut knuffel::decode::Context<S>,
    ) -> Self {
        let mut seen_keys: HashMap<BindIdentity, &knuffel::ast::SpannedNode<S>> = HashMap::new();
        let mut binds = Vec::new();

        for child in node.children() {
            match <Bind as knuffel::Decode<S>>::decode_node(child, ctx) {
                Err(e) => ctx.emit_error(e),
                Ok(bind) => match seen_keys.entry(bind.identity()) {
                    Entry::Occupied(entry) => {
                        // Even though it's technically incorrect, we use
                        // `DecodeError::Missing` here because it labels the bind with
                        // "node starts here", which is the least bad option
                        ctx.emit_error(DecodeError::missing(
                            entry.get(),
                            "keybind first defined here",
                        ));
                        ctx.emit_error(DecodeError::unexpected(
                            &child.node_name,
                            "keybind",
                            "duplicate keybind later defined here",
                        ));
                    }
                    Entry::Vacant(entry) => {
                        entry.insert(child);
                        binds.push(bind);
                    }
                },
            }
        }
        Self(binds)
    }
}

/// Decode a node whose single argument is a sway command string.
///
/// A bind's `command` and a window rule's `sway-for-window-command` both take
/// one, and both refuse an empty one: the string is parsed only when the key
/// is pressed or the window maps, so a blank one would be a silent no-op.
/// `None` means the errors have been emitted and the caller should fall back.
pub(crate) fn decode_sway_command<S: knuffel::traits::ErrorSpan>(
    node: &knuffel::ast::SpannedNode<S>,
    ctx: &mut knuffel::decode::Context<S>,
) -> Option<String> {
    let name = &*node.node_name;
    let [argument] = &node.arguments[..] else {
        ctx.emit_error(DecodeError::unexpected(
            node,
            "node",
            format!("expected {name} \"<sway command>\""),
        ));
        return None;
    };
    // Knuffel's own `String` decoder refuses a type annotation on the literal
    // (`knuffel-3.2.0/src/convert.rs:144-155`). This decoder reads the
    // argument by hand, so it has to refuse one too: without this check
    // `sway-for-window-command (bogus)"nop"` would be accepted here while the
    // same annotation is an error on every other string in the config.
    if let Some(annotation) = &argument.type_name {
        ctx.emit_error(DecodeError::TypeName {
            span: annotation.span().clone(),
            found: Some((**annotation).clone()),
            expected: knuffel::errors::ExpectedType::no_type(),
            rust_type: "String",
        });
        return None;
    }
    let knuffel::ast::Literal::String(command) = &*argument.literal else {
        ctx.emit_error(DecodeError::unexpected(
            &argument.literal,
            "argument",
            format!("{name} must be a quoted string"),
        ));
        return None;
    };
    if command.trim().is_empty() {
        ctx.emit_error(DecodeError::unexpected(
            &argument.literal,
            "argument",
            format!("{name} must not be empty"),
        ));
        return None;
    }
    if node.children.is_some() || !node.properties.is_empty() {
        ctx.emit_error(DecodeError::unexpected(
            node,
            "node",
            format!("{name} accepts one quoted string and no children or properties"),
        ));
        return None;
    }
    Some(command.to_string())
}

#[derive(Clone)]
struct BindProps {
    mouse_regions: MouseRegions,
    input_device: String,
    release: bool,
    repeat: bool,
    cooldown: Option<Duration>,
    allow_when_locked: bool,
    allow_when_locked_set: bool,
    allow_inhibiting: bool,
    hotkey_overlay_title: Option<Option<String>>,
}

impl Default for BindProps {
    fn default() -> Self {
        Self {
            mouse_regions: MouseRegions::empty(),
            input_device: "*".to_owned(),
            release: false,
            repeat: true,
            cooldown: None,
            allow_when_locked: false,
            allow_when_locked_set: false,
            allow_inhibiting: true,
            hotkey_overlay_title: None,
        }
    }
}

impl BindProps {
    fn decode<S: knuffel::traits::ErrorSpan>(
        node: &knuffel::ast::SpannedNode<S>,
        ctx: &mut knuffel::decode::Context<S>,
    ) -> Result<Self, DecodeError<S>> {
        let mut props = Self::default();
        for (name, val) in &node.properties {
            match &***name {
                "mouse-regions" => {
                    let regions: String = knuffel::traits::DecodeScalar::decode(val, ctx)?;
                    for region in regions.split('+') {
                        props.mouse_regions |= match region {
                            "titlebar" => MouseRegions::TITLEBAR,
                            "border" => MouseRegions::BORDER,
                            "contents" => MouseRegions::CONTENTS,
                            _ => {
                                ctx.emit_error(DecodeError::unexpected(
                                    name,
                                    "property",
                                    "mouse-regions must contain titlebar, border, or contents",
                                ));
                                MouseRegions::empty()
                            }
                        };
                    }
                }
                "input-device" => {
                    props.input_device = knuffel::traits::DecodeScalar::decode(val, ctx)?;
                    if props.input_device.is_empty() {
                        ctx.emit_error(DecodeError::unexpected(
                            &val.literal,
                            "property value",
                            "input-device must not be empty",
                        ));
                    }
                }
                "release" => props.release = knuffel::traits::DecodeScalar::decode(val, ctx)?,
                "repeat" => props.repeat = knuffel::traits::DecodeScalar::decode(val, ctx)?,
                "cooldown-ms" => {
                    props.cooldown = Some(Duration::from_millis(
                        knuffel::traits::DecodeScalar::decode(val, ctx)?,
                    ));
                }
                "allow-when-locked" => {
                    props.allow_when_locked = knuffel::traits::DecodeScalar::decode(val, ctx)?;
                    props.allow_when_locked_set = true;
                }
                "allow-inhibiting" => {
                    props.allow_inhibiting = knuffel::traits::DecodeScalar::decode(val, ctx)?;
                }
                "hotkey-overlay-title" => {
                    props.hotkey_overlay_title =
                        Some(knuffel::traits::DecodeScalar::decode(val, ctx)?);
                }
                name_str => ctx.emit_error(DecodeError::unexpected(
                    name,
                    "property",
                    format!("unexpected property `{}`", name_str.escape_default()),
                )),
            }
        }
        if props.release {
            props.repeat = false;
        }
        Ok(props)
    }

    fn into_bind(self, key: Key, group: Option<u8>, action: Action) -> Bind {
        Bind {
            key,
            action,
            mouse_regions: self.mouse_regions,
            input_device: self.input_device,
            group,
            release: self.release,
            repeat: self.repeat,
            cooldown: self.cooldown,
            allow_when_locked: self.allow_when_locked,
            allow_inhibiting: self.allow_inhibiting,
            hotkey_overlay_title: self.hotkey_overlay_title,
        }
    }

    /// A harmless placeholder, so the parent can still diagnose duplicate
    /// keys when the action did not decode. Only the properties that make up
    /// the bind's identity are kept; the rest take their defaults.
    fn dummy(&self, key: Key, group: Option<u8>) -> Bind {
        Self {
            mouse_regions: self.mouse_regions,
            input_device: self.input_device.clone(),
            release: self.release,
            ..Self::default()
        }
        .into_bind(key, group, Action::Spawn(vec![]))
    }
}

fn split_group<S: knuffel::traits::ErrorSpan>(
    node: &knuffel::ast::SpannedNode<S>,
    ctx: &mut knuffel::decode::Context<S>,
) -> (String, Option<u8>) {
    let mut group = None;
    let mut parts = node.node_name.split('+').collect::<Vec<_>>();
    parts.retain(|part| {
        let value = if *part == "Mode_switch" {
            Some("2")
        } else {
            part.strip_prefix("Group")
        };
        let Some(value) = value else { return true };
        match value.parse::<u8>() {
            Ok(value @ 1..=4) if group.is_none() => group = Some(value - 1),
            _ => ctx.emit_error(DecodeError::unexpected(
                &node.node_name,
                "keybind",
                "exactly one XKB group from Group1 to Group4 is allowed",
            )),
        }
        false
    });
    (parts.join("+"), group)
}

impl<S> knuffel::Decode<S> for Binds
where
    S: knuffel::traits::ErrorSpan,
{
    fn decode_node(
        node: &knuffel::ast::SpannedNode<S>,
        ctx: &mut knuffel::decode::Context<S>,
    ) -> Result<Self, DecodeError<S>> {
        expect_only_children(node, ctx);
        Ok(Self::decode_children(node, ctx))
    }
}

impl<S> knuffel::Decode<S> for Bind
where
    S: knuffel::traits::ErrorSpan,
{
    fn decode_node(
        node: &knuffel::ast::SpannedNode<S>,
        ctx: &mut knuffel::decode::Context<S>,
    ) -> Result<Self, DecodeError<S>> {
        if let Some(type_name) = &node.type_name {
            ctx.emit_error(DecodeError::unexpected(
                type_name,
                "type name",
                "no type name expected for this node",
            ));
        }

        for val in node.arguments.iter() {
            ctx.emit_error(DecodeError::unexpected(
                &val.literal,
                "argument",
                "no arguments expected for this node",
            ));
        }

        let (key_name, group) = split_group(node, ctx);
        let key = key_name
            .parse::<Key>()
            .map_err(|e| DecodeError::conversion(&node.node_name, e.wrap_err("invalid keybind")))?;

        let props = BindProps::decode(node, ctx)?;
        let keyboard_trigger = key.trigger.is_keyboard();
        if keyboard_trigger && !props.mouse_regions.is_empty() {
            ctx.emit_error(DecodeError::unexpected(
                &node.node_name,
                "keybind",
                "mouse-regions requires a pointer trigger",
            ));
        }
        if !keyboard_trigger && group.is_some() {
            ctx.emit_error(DecodeError::unexpected(
                &node.node_name,
                "keybind",
                "XKB groups require a keyboard trigger",
            ));
        }

        let mut children = node.children();

        // If the action is invalid but the key is fine, we still want to return something.
        // That way, the parent can handle the existence of duplicate keybinds,
        // even if their contents are not valid.
        let dummy = props.dummy(key, group);

        if let Some(child) = children.next() {
            for unwanted_child in children {
                ctx.emit_error(DecodeError::unexpected(
                    unwanted_child,
                    "node",
                    "only one action is allowed per keybind",
                ));
            }
            if child.node_name.as_ref() == "command" {
                let Some(command) = decode_sway_command(child, ctx) else {
                    return Ok(dummy);
                };
                return Ok(props.into_bind(key, group, Action::SwayCommand(command)));
            }
            match Action::decode_node(child, ctx) {
                Ok(action) => {
                    if !matches!(action, Action::Spawn(_) | Action::SpawnSh(_))
                        && props.allow_when_locked_set
                    {
                        if let Some((node, _)) = node
                            .properties
                            .iter()
                            .find(|(name, _)| name.to_string() == "allow-when-locked")
                        {
                            ctx.emit_error(DecodeError::unexpected(
                                node,
                                "property",
                                "allow-when-locked can only be set on spawn binds",
                            ));
                        }
                    }

                    // The toggle-inhibit action must always be uninhibitable.
                    // Otherwise, it would be impossible to trigger it.
                    let mut props = props;
                    if matches!(action, Action::ToggleKeyboardShortcutsInhibit) {
                        props.allow_inhibiting = false;
                    }

                    Ok(props.into_bind(key, group, action))
                }
                Err(e) => {
                    ctx.emit_error(e);
                    Ok(dummy)
                }
            }
        } else {
            ctx.emit_error(DecodeError::missing(
                node,
                "expected an action for this keybind",
            ));
            Ok(dummy)
        }
    }
}
