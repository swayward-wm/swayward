use serde::{Deserialize, Serialize};

/// The response to `GET_VERSION`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    pub human_readable: String,
    pub variant: String,
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
    pub loaded_config_file_name: String,
}

/// One result in a `RUN_COMMAND` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandOutcome {
    pub success: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parse_error: Option<bool>,
}

/// Sway IPC request and reply message types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u32)]
pub enum MessageType {
    RunCommand = 0,
    GetWorkspaces = 1,
    Subscribe = 2,
    GetOutputs = 3,
    GetTree = 4,
    GetMarks = 5,
    GetBarConfig = 6,
    GetVersion = 7,
    GetBindingModes = 8,
    GetConfig = 9,
    SendTick = 10,
    GetBindingState = 12,
    GetInputs = 100,
    GetSeats = 101,
}

impl MessageType {
    /// Look up a swaymsg message type name, ignoring ASCII case.
    /// Both `command` (swaymsg's spelling) and `run_command` are accepted.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "command" | "run_command" => Self::RunCommand,
            "get_workspaces" => Self::GetWorkspaces,
            "subscribe" => Self::Subscribe,
            "get_outputs" => Self::GetOutputs,
            "get_tree" => Self::GetTree,
            "get_marks" => Self::GetMarks,
            "get_bar_config" => Self::GetBarConfig,
            "get_version" => Self::GetVersion,
            "get_binding_modes" => Self::GetBindingModes,
            "get_config" => Self::GetConfig,
            "send_tick" => Self::SendTick,
            "get_binding_state" => Self::GetBindingState,
            "get_inputs" => Self::GetInputs,
            "get_seats" => Self::GetSeats,
            _ => return None,
        })
    }
}

impl TryFrom<u32> for MessageType {
    type Error = u32;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        Ok(match value {
            0 => Self::RunCommand,
            1 => Self::GetWorkspaces,
            2 => Self::Subscribe,
            3 => Self::GetOutputs,
            4 => Self::GetTree,
            5 => Self::GetMarks,
            6 => Self::GetBarConfig,
            7 => Self::GetVersion,
            8 => Self::GetBindingModes,
            9 => Self::GetConfig,
            10 => Self::SendTick,
            12 => Self::GetBindingState,
            100 => Self::GetInputs,
            101 => Self::GetSeats,
            value => return Err(value),
        })
    }
}
