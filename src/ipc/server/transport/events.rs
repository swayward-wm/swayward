use std::cell::OnceCell;

use super::*;

pub(super) struct BroadcastEvent {
    event: Event,
    frame: OnceCell<anyhow::Result<Option<Rc<Vec<u8>>>>>,
}

impl BroadcastEvent {
    pub(super) fn new(event: Event) -> Self {
        Self {
            event,
            frame: OnceCell::new(),
        }
    }

    pub(super) fn frame(
        &self,
        query_state: &RefCell<QueryState>,
    ) -> anyhow::Result<Option<Rc<Vec<u8>>>> {
        let encode = || encode_event(&self.event, query_state).map(|frame| frame.map(Rc::new));
        // The other payloads come entirely from the event. A WindowMoved
        // looks up the live baseline when each client dequeues it.
        if matches!(self.event, Event::WindowMoved { .. }) {
            return encode();
        }
        self.frame
            .get_or_init(encode)
            .as_ref()
            .cloned()
            .map_err(|error| anyhow::anyhow!("{error:#}"))
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static EVENT_FRAME_ENCODES: Cell<usize> = const { Cell::new(0) };
}

fn encode_event(
    event: &Event,
    query_state: &RefCell<QueryState>,
) -> anyhow::Result<Option<Vec<u8>>> {
    #[cfg(test)]
    EVENT_FRAME_ENCODES.set(EVENT_FRAME_ENCODES.get() + 1);

    // Sway's json-c tick escapes the payload but leaves non-UTF-8 bytes
    // unchanged. Its NUL-terminated string also truncates at an embedded NUL
    // (`sway/sway/ipc-server.c:480-492,671-676`).
    if let Event::Tick { payload, first } = event {
        let c_payload = payload.split(|&b| b == 0).next().unwrap_or(&[]);
        let mut json = format!(r#"{{ "first": {first}, "payload": ""#).into_bytes();
        json_escape_into(c_payload, &mut json);
        json.extend_from_slice(br#"" }"#);
        let frame = swayward_ipc::wire::encode_raw_bytes(SwayEventType::Tick as u32, &json)?;
        return Ok(Some(frame));
    }

    let Some((msg_type, payload)) = sway_event(event, query_state) else {
        return Ok(None);
    };
    let payload = serde_json::to_string(&payload).context("error formatting event")?;
    Ok(Some(encode_raw(msg_type as u32, &payload)?))
}

#[repr(u32)]
pub(super) enum SwayEventType {
    Workspace = 0x8000_0000,
    Output = 0x8000_0001,
    Mode = 0x8000_0002,
    Window = 0x8000_0003,
    Binding = 0x8000_0005,
    Shutdown = 0x8000_0006,
    Tick = 0x8000_0007,
    Input = 0x8000_0015,
}

impl SwayEventType {
    /// The subscription bit this family is delivered under.
    pub(super) fn interest(&self) -> EventFamilies {
        match self {
            Self::Workspace => EventFamilies::WORKSPACE,
            Self::Output => EventFamilies::OUTPUT,
            Self::Mode => EventFamilies::MODE,
            Self::Window => EventFamilies::WINDOW,
            Self::Binding => EventFamilies::BINDING,
            Self::Shutdown => EventFamilies::SHUTDOWN,
            Self::Tick => EventFamilies::TICK,
            Self::Input => EventFamilies::INPUT,
        }
    }
}

/// The sway event families one client subscribed to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::ipc::server) struct EventFamilies(u16);

impl EventFamilies {
    pub(in crate::ipc::server) const NONE: Self = Self(0);
    pub(in crate::ipc::server) const WORKSPACE: Self = Self(1 << 0);
    pub(in crate::ipc::server) const OUTPUT: Self = Self(1 << 1);
    pub(in crate::ipc::server) const MODE: Self = Self(1 << 2);
    pub(in crate::ipc::server) const WINDOW: Self = Self(1 << 3);
    pub(in crate::ipc::server) const BARCONFIG_UPDATE: Self = Self(1 << 4);
    pub(in crate::ipc::server) const BINDING: Self = Self(1 << 5);
    pub(in crate::ipc::server) const SHUTDOWN: Self = Self(1 << 6);
    pub(in crate::ipc::server) const TICK: Self = Self(1 << 7);
    pub(in crate::ipc::server) const BAR_STATE_UPDATE: Self = Self(1 << 8);
    pub(in crate::ipc::server) const INPUT: Self = Self(1 << 9);
    /// The families a refresh's tree diff serves. `output` stays with them:
    /// a transaction places its output change relative to the diff's
    /// `workspace::empty` (`event_bridge/transaction/ordering.rs`), so an
    /// `output` subscriber keeps the diff that ordering is built on.
    pub(in crate::ipc::server) const TREE: Self =
        Self(Self::WORKSPACE.0 | Self::OUTPUT.0 | Self::WINDOW.0);

    /// The family a subscribe request names, or `None` for one sway does not
    /// support (`sway/sway/ipc-server.c:733-765`).
    pub(super) fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "workspace" => Self::WORKSPACE,
            "output" => Self::OUTPUT,
            "mode" => Self::MODE,
            "window" => Self::WINDOW,
            "barconfig_update" => Self::BARCONFIG_UPDATE,
            "bar_state_update" => Self::BAR_STATE_UPDATE,
            "binding" => Self::BINDING,
            "shutdown" => Self::SHUTDOWN,
            "tick" => Self::TICK,
            "input" => Self::INPUT,
            _ => return None,
        })
    }

    pub(in crate::ipc::server) fn is_empty(self) -> bool {
        self == Self::NONE
    }

    pub(in crate::ipc::server) fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    pub(in crate::ipc::server) fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// The sway event family that carries `event`, or `None` for the
/// legacy-protocol bookkeeping the event bridge keeps for its own diffs: no
/// sway client can receive those, so they are never queued to a subscriber.
pub(super) fn event_type(event: &Event) -> Option<SwayEventType> {
    Some(match event {
        Event::OutputChanged => SwayEventType::Output,
        Event::SwayInputChanged { .. } => SwayEventType::Input,
        Event::WorkspaceEmptied { .. }
        | Event::WorkspaceReloaded
        | Event::WorkspaceInitialized { .. }
        | Event::WorkspaceRenamed { .. }
        | Event::WorkspaceMoved { .. }
        | Event::WorkspaceUrgencyChanged { .. }
        | Event::WorkspaceFocusChanged { .. } => SwayEventType::Workspace,
        Event::Shutdown { .. } => SwayEventType::Shutdown,
        Event::Tick { .. } => SwayEventType::Tick,
        Event::BindingModeChanged { .. } => SwayEventType::Mode,
        Event::SwayBinding { .. } => SwayEventType::Binding,
        Event::SwayWindowChanged { .. } | Event::WindowMoved { .. } => SwayEventType::Window,
        Event::WorkspaceActiveWindowChanged { .. }
        | Event::WorkspacesChanged { .. }
        | Event::WorkspaceActivated { .. }
        | Event::WindowsChanged { .. }
        | Event::WindowOpenedOrChanged { .. }
        | Event::WindowClosed { .. }
        | Event::WindowFocusTimestampChanged { .. }
        | Event::WindowUrgencyChanged { .. }
        | Event::WindowLayoutsChanged { .. }
        | Event::WindowFocusChanged { .. }
        | Event::KeyboardLayoutsChanged { .. }
        | Event::KeyboardLayoutSwitched { .. } => return None,
    })
}

/// The subscription bit a client needs to be sent `event`.
pub(super) fn event_interest(event: &Event) -> EventFamilies {
    event_type(event).map_or(EventFamilies::NONE, |event_type| event_type.interest())
}

fn sway_event(
    event: &Event,
    query_state: &RefCell<QueryState>,
) -> Option<(SwayEventType, serde_json::Value)> {
    let event_type = event_type(event)?;
    let payload = match event {
        Event::OutputChanged => serde_json::json!({"change":"unspecified"}),
        Event::SwayInputChanged { change, input } => {
            serde_json::json!({"change":change,"input":input})
        }
        Event::WorkspaceEmptied { current } => {
            serde_json::json!({"change":"empty","old":null,"current":current})
        }
        Event::WorkspaceReloaded => {
            serde_json::json!({"change":"reload","old":null,"current":null})
        }
        Event::WorkspaceInitialized { current } => {
            serde_json::json!({"change":"init","old":null,"current":current})
        }
        Event::WorkspaceRenamed { current } => {
            serde_json::json!({"change":"rename","old":null,"current":current})
        }
        Event::WorkspaceMoved { current } => {
            serde_json::json!({"change":"move","old":null,"current":current})
        }
        Event::WorkspaceUrgencyChanged { current, .. } => {
            serde_json::json!({"change":"urgent","old":null,"current":current})
        }
        Event::WorkspaceFocusChanged { old, current } => {
            serde_json::json!({"change":"focus","old":old,"current":current})
        }
        Event::Shutdown { reason } => serde_json::json!({"change":reason}),
        Event::BindingModeChanged { mode, pango_markup } => {
            serde_json::json!({"change":mode,"pango_markup":pango_markup})
        }
        Event::SwayBinding {
            command,
            event_state_mask,
            input_codes,
            input_code,
            symbols,
            symbol,
            input_type,
        } => serde_json::json!({
            "change":"run",
            "binding": {
                "command": command,
                "event_state_mask": event_state_mask,
                "input_codes": input_codes,
                "input_code": input_code,
                "symbols": symbols,
                "symbol": symbol,
                "input_type": input_type,
            }
        }),
        Event::SwayWindowChanged { change, container } => {
            serde_json::json!({"change":change,"container":container})
        }
        Event::WindowMoved { id } => {
            let container = query_state
                .borrow()
                .event_baseline_tree
                .as_ref()
                .and_then(|tree| find_node(tree, *id))
                .map(|node| serde_json::to_value(node).unwrap_or_default());
            serde_json::json!({"change":"move","container":container})
        }
        _ => return None,
    };
    Some((event_type, payload))
}
