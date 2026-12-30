use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use std::{env, io, process};

use anyhow::Context;
use async_channel::{Receiver, Sender};
use calloop::io::Async;
use futures_util::io::{AsyncRead, AsyncReadExt};
use futures_util::{select_biased, AsyncWrite, FutureExt as _};
use smithay::reexports::calloop::channel::{self, Event as ChannelEvent};
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::{Interest, LoopHandle, Mode, PostAction, RegistrationToken};
use smithay::reexports::rustix::fs::unlink;
use smithay::reexports::rustix::io::Errno;
use swayward_ipc::legacy::{Event, Workspace};
use swayward_ipc::state::{EventStreamState, EventStreamStatePart as _};
use swayward_ipc::wire::{
    decode_header_raw, encode, encode_raw, CLOSE_SENTINEL, HEADER_SIZE, MAX_PAYLOAD_SIZE,
};
use swayward_ipc::{
    CommandOutcome, KeyboardLayouts, MessageType, Timestamp, Version, WindowLayout,
};

use crate::ipc::tree::{describe_tree_with_state, describe_workspaces_with_marks, OutputState};
use crate::layout::workspace::WorkspaceId;
use crate::swayward::State;
use crate::utils::{version, with_toplevel_role, SWAYWARD_IPC_VERSION};
use crate::window::Mapped;

mod event_bridge;
mod query_state;
mod requests;
mod stall;
mod transport;
mod tree_index;

#[cfg(test)]
pub(crate) use event_bridge::settled_tree_builds;
pub(crate) use event_bridge::ScratchpadEventOrder;
use event_bridge::WorkspaceEventTransaction;
pub(crate) use query_state::keyboard_layouts;
#[cfg(test)]
pub(crate) use query_state::{find_node_by_id, ipc_outputs_snapshot};
use query_state::{query_reply, serialize_outcomes, QueryState};
use stall::StallTimer;
use transport::{
    bind_listener, default_socket_path, on_new_ipc_client, select_socket_path, socket_dir,
    ClientCtx, CommandRequest, EventFamilies, EventStreamSender, RequestKind,
};
use tree_index::{find_node, TreeIndex};

const INITIAL_WRITE_BUFFER_SIZE: usize = 128;
const MAX_WRITE_BUFFER_SIZE: usize = 4_000_000;
static IPC_SOCKET_ID: AtomicU64 = AtomicU64::new(0);
#[cfg(test)]
static TEST_SOCKET_ID: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
pub(crate) fn test_socket_path(label: &str) -> PathBuf {
    env::var_os("SWAYWARD_TEST_TMPDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/var/tmp"))
        .join(format!(
            "swayward-{label}-{}.{}",
            process::id(),
            TEST_SOCKET_ID.fetch_add(1, Ordering::Relaxed)
        ))
}

/// Rate limit for `accept` warnings when failures persist across retries.
#[derive(Default)]
struct AcceptWarnings {
    last: Option<Instant>,
}

impl AcceptWarnings {
    const INTERVAL: Duration = Duration::from_secs(5);

    fn should_log(&mut self, now: Instant) -> bool {
        let due = self
            .last
            .is_none_or(|last| now.saturating_duration_since(last) >= Self::INTERVAL);
        if due {
            self.last = Some(now);
        }
        due
    }
}

/// Accept IPC clients from `listener` for as long as the event loop runs.
fn accept_clients(
    event_loop: &LoopHandle<'static, State>,
    listener: UnixListener,
    mut accept: impl FnMut(&UnixListener) -> io::Result<(UnixStream, SocketAddr)> + 'static,
) -> anyhow::Result<()> {
    let source = Generic::new(listener, Interest::READ, Mode::Level);
    let listener_token = Rc::new(Cell::new(None::<RegistrationToken>));
    let callback_token = listener_token.clone();
    let weak_handle = event_loop.downgrade();
    let mut warnings = AcceptWarnings::default();
    let token = event_loop.insert_source(source, move |_, socket, state| {
        match accept(socket) {
            Ok((stream, _)) => on_new_ipc_client(state, stream),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
            Err(e) => {
                // Returning the error would end the event loop and the session.
                if warnings.should_log(Instant::now()) {
                    warn!("error accepting IPC client: {e}");
                }
                if matches!(
                    e.kind(),
                    io::ErrorKind::ConnectionAborted | io::ErrorKind::Interrupted
                ) {
                    return Ok(PostAction::Continue);
                }

                let (Some(token), Some(handle)) = (callback_token.get(), weak_handle.upgrade())
                else {
                    return Ok(PostAction::Continue);
                };
                // A pending connection keeps this level-triggered source readable.
                // Back off with a timer that needs no new FD even under EMFILE.
                let timer = Timer::from_duration(Duration::from_millis(100));
                let retry_handle = weak_handle.clone();
                if handle
                    .insert_source(timer, move |_, _, _| {
                        if let Some(handle) = retry_handle.upgrade() {
                            let _ = handle.enable(&token);
                        }
                        TimeoutAction::Drop
                    })
                    .is_ok()
                {
                    return Ok(PostAction::Disable);
                }
            }
        }
        Ok(PostAction::Continue)
    })?;
    listener_token.set(Some(token));
    Ok(())
}

pub struct IpcServer {
    pub socket_path: Option<PathBuf>,
    event_streams: Rc<RefCell<Vec<EventStreamSender>>>,
    next_event_stream_id: Rc<Cell<u64>>,
    event_stream_state: Rc<RefCell<EventStreamState>>,
    query_state: Rc<RefCell<QueryState>>,
    workspace_events: RefCell<Option<WorkspaceEventTransaction>>,
    /// Open `execute` calls. A runtime `for_window` rule re-enters the
    /// executor mid-command; only the outermost commit flushes.
    workspace_event_depth: Cell<u32>,
    commands: channel::Sender<CommandRequest>,
}

impl IpcServer {
    pub fn start(
        event_loop: &LoopHandle<'static, State>,
        wayland_socket_name: Option<&OsStr>,
    ) -> anyhow::Result<Self> {
        let socket_path = wayland_socket_name.map(|wayland_socket_name| {
            let default = default_socket_path(
                socket_dir(),
                wayland_socket_name,
                process::id(),
                IPC_SOCKET_ID.fetch_add(1, Ordering::Relaxed),
            );
            select_socket_path(default, env::var_os("SWAYSOCK").map(Into::into))
        });
        Self::start_at(event_loop, socket_path)
    }

    pub(crate) fn start_at(
        event_loop: &LoopHandle<'static, State>,
        socket_path: Option<PathBuf>,
    ) -> anyhow::Result<Self> {
        let _span = tracy_client::span!("Ipc::start");

        let (commands, command_rx) = channel::channel::<CommandRequest>();
        event_loop
            .insert_source(command_rx, |event, _, state| {
                if let ChannelEvent::Msg(request) = event {
                    let outcome = match request.kind {
                        RequestKind::Command(input) => {
                            serialize_outcomes(&crate::command::execute(state, &input)).into_bytes()
                        }
                        RequestKind::Query(msg_type) => query_reply(state, msg_type)
                            .unwrap_or_else(|| {
                                br#"{"success":false,"error":"not implemented"}"#.to_vec()
                            }),
                        RequestKind::Subscribe { stream, interest } => {
                            state.ipc_subscribe_event_stream(stream, interest);
                            Vec::new()
                        }
                    };
                    let _ = request.reply.send_blocking(outcome);
                }
            })
            .map_err(|error| anyhow::anyhow!(error.error))?;

        let socket_path = if let Some(socket_path) = socket_path {
            accept_clients(
                event_loop,
                bind_listener(&socket_path)?,
                UnixListener::accept,
            )?;
            Some(socket_path)
        } else {
            None
        };

        Ok(Self {
            socket_path,
            event_streams: Rc::new(RefCell::new(Vec::new())),
            next_event_stream_id: Rc::new(Cell::new(0)),
            event_stream_state: Rc::new(RefCell::new(EventStreamState::default())),
            query_state: Rc::new(RefCell::new(QueryState::default())),
            workspace_events: RefCell::new(None),
            workspace_event_depth: Cell::new(0),
            commands,
        })
    }

    pub(crate) fn has_event_streams(&self) -> bool {
        !self.event_streams.borrow().is_empty()
    }

    /// Whether a subscriber receives an event the tree diff produces. Only
    /// then does a refresh describe the tree.
    fn has_tree_interest(&self) -> bool {
        self.has_event_family(EventFamilies::TREE)
    }

    /// Whether a subscriber is sent an event of a family in `families`, by
    /// the same test [`Self::send_event_now`] delivers with.
    fn has_event_family(&self, families: EventFamilies) -> bool {
        self.event_streams
            .borrow()
            .iter()
            .any(|stream| stream.interest.get().intersects(families))
    }

    /// Add `interest` to event stream `id`, if it is still connected.
    fn arm_event_stream(&self, id: u64, interest: EventFamilies) {
        if let Some(stream) = self
            .event_streams
            .borrow()
            .iter()
            .find(|stream| stream.id == id)
        {
            stream.interest.set(stream.interest.get().union(interest));
        }
    }

    #[cfg(test)]
    pub(crate) fn event_stream_count(&self) -> usize {
        self.event_streams.borrow().len()
    }

    /// Record the config path that GET_VERSION reports.
    ///
    /// Called at startup and on reload; without it the field is empty.
    pub fn set_loaded_config_file_name(&self, path: String) {
        self.query_state.borrow_mut().loaded_config_file_name = path;
    }

    pub(crate) fn send_event(&self, event: Event) {
        if let Some(transaction) = self.workspace_events.borrow_mut().as_mut() {
            transaction.events.push(event);
            return;
        }
        self.send_event_now(event);
    }

    fn send_event_now(&self, event: Event) {
        trace!(event_type = event.kind(), "emitting IPC event");
        // An event outside a subscriber's families would take a slot in its
        // bounded queue, and a full queue disconnects the client, for an
        // event the client is never sent. Legacy-only events reach no one.
        let family = transport::event_interest(&event);
        if family.is_empty() {
            return;
        }
        let mut streams = self.event_streams.borrow_mut();
        let mut to_remove = Vec::new();
        for (idx, stream) in streams.iter_mut().enumerate() {
            if stream.interest.get().intersects(family)
                && stream.events.try_send(event.clone()).is_err()
            {
                to_remove.push(idx);
            }
        }
        for idx in to_remove.into_iter().rev() {
            let stream = streams.swap_remove(idx);
            let _ = stream.disconnect.send_blocking(());
        }
    }
}

/// Append `bytes` to `out` escaped the way json-c escapes a string, which is
/// how sway writes a tick payload and a command error it builds from client
/// bytes (`json-c/json_object.c:json_escape_str`, used by
/// `json_object_new_string`): `"`, `\` and `/` take a backslash, the named
/// control characters take their short form, every other byte below 0x20
/// becomes `\u00XX`, and a byte at or above 0x80 is copied unchanged, so a
/// payload that is not UTF-8 still reaches the client byte for byte.
pub(super) fn json_escape_into(bytes: &[u8], out: &mut Vec<u8>) {
    for &byte in bytes {
        match byte {
            b'"' => out.extend_from_slice(br#"\""#),
            b'\\' => out.extend_from_slice(br"\\"),
            b'/' => out.extend_from_slice(br"\/"),
            0x08 => out.extend_from_slice(br"\b"),
            0x0c => out.extend_from_slice(br"\f"),
            b'\n' => out.extend_from_slice(br"\n"),
            b'\r' => out.extend_from_slice(br"\r"),
            b'\t' => out.extend_from_slice(br"\t"),
            0x00..=0x1f => out.extend_from_slice(format!("\\u{byte:04x}").as_bytes()),
            byte => out.push(byte),
        }
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        if let Some(socket_path) = &self.socket_path {
            let _ = unlink(socket_path);
        }
    }
}

#[cfg(test)]
mod tests;
