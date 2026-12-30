use directories::BaseDirs;

use super::requests::dispatch;

#[path = "transport/events.rs"]
mod events;
pub(super) use events::reaches_sway_clients;
use events::{sway_event, SwayEventType};

use super::*;

struct EventStreamClient {
    pub(super) registration: EventStreamRegistration,
    pub(super) events: Receiver<Event>,
    pub(super) disconnect: Receiver<()>,
    pub(super) read: Box<dyn AsyncRead + Unpin>,
    pub(super) write: Box<dyn AsyncWrite + Unpin>,
    pub(super) subscriptions: HashSet<String>,
    /// Shared with this client's [`EventStreamSender::tick`].
    pub(super) tick: Rc<Cell<bool>>,
    pub(super) stall: StallTimer,
    pub(super) ctx: ClientCtx,
}

#[derive(Clone)]
pub(super) struct ClientCtx {
    pub(super) query_state: Rc<RefCell<QueryState>>,
    pub(super) event_streams: Rc<RefCell<Vec<EventStreamSender>>>,
    pub(super) next_event_stream_id: Rc<Cell<u64>>,
    pub(super) commands: channel::Sender<CommandRequest>,
}

/// Removes a subscriber's sender when its client future exits, whether by a
/// clean close, EOF or an error, instead of waiting for the next event to
/// discover the dead channel.
pub(super) struct EventStreamRegistration {
    id: u64,
    event_streams: Rc<RefCell<Vec<EventStreamSender>>>,
}

impl Drop for EventStreamRegistration {
    fn drop(&mut self) {
        self.event_streams
            .borrow_mut()
            .retain(|stream| stream.id != self.id);
    }
}

pub(super) struct EventStreamSender {
    pub(super) id: u64,
    pub(super) events: Sender<Event>,
    pub(super) disconnect: Sender<()>,
    /// Whether the client subscribed to `tick`. SEND_TICK queues only for
    /// these, so tick traffic cannot fill another subscriber's queue. Set
    /// again when the client subscribes to more families later.
    pub(super) tick: Rc<Cell<bool>>,
}

pub(super) struct CommandRequest {
    pub(super) kind: RequestKind,
    /// The serialised reply.
    pub(super) reply: Sender<Vec<u8>>,
}

pub(super) enum RequestKind {
    Command(String),
    /// Serialise one query reply from live compositor state.
    Query(MessageType),
    /// Establish an event diff baseline immediately before subscribing.
    RefreshEventState,
}

pub(super) fn socket_dir() -> PathBuf {
    socket_dir_from(BaseDirs::new().and_then(|dirs| dirs.runtime_dir().map(PathBuf::from)))
}

pub(super) fn socket_dir_from(runtime_dir: Option<PathBuf>) -> PathBuf {
    runtime_dir.unwrap_or_else(env::temp_dir)
}

pub(super) fn default_socket_path(
    dir: PathBuf,
    wayland_socket_name: &OsStr,
    pid: u32,
    id: u64,
) -> PathBuf {
    dir.join(format!(
        "swayward-ipc.{}.{pid}.{id}.sock",
        wayland_socket_name.to_string_lossy()
    ))
}

pub(super) fn select_socket_path(default: PathBuf, requested: Option<PathBuf>) -> PathBuf {
    requested.filter(|path| !path.exists()).unwrap_or(default)
}

pub(super) fn bind_listener(path: &std::path::Path) -> anyhow::Result<UnixListener> {
    match unlink(path) {
        Ok(()) => (),
        Err(Errno::NOENT) => (),
        Err(error) => {
            return Err(io::Error::from_raw_os_error(error.raw_os_error()))
                .context("error removing stale IPC socket")
        }
    }
    let listener = UnixListener::bind(path).context("error binding socket")?;
    listener
        .set_nonblocking(true)
        .context("error setting socket to non-blocking")?;
    Ok(listener)
}

pub(super) fn on_new_ipc_client(state: &mut State, stream: UnixStream) {
    let Some(server) = &state.swayward.ipc_server else {
        return;
    };
    let ctx = ClientCtx {
        query_state: server.query_state.clone(),
        event_streams: server.event_streams.clone(),
        next_event_stream_id: server.next_event_stream_id.clone(),
        commands: server.commands.clone(),
    };
    let stall = StallTimer::new(
        state.swayward.event_loop.clone(),
        state.swayward.config.clone(),
    );
    let stream = match state.swayward.event_loop.adapt_io(stream) {
        Ok(stream) => stream,
        Err(err) => {
            warn!("error making IPC stream async: {err:?}");
            return;
        }
    };
    let future = async move {
        if let Err(err) = handle_client(ctx, stream, stall).await {
            warn!("error handling IPC client: {err:?}");
        }
    };
    if let Err(err) = state.swayward.scheduler.schedule(future) {
        warn!("error scheduling IPC stream future: {err:?}");
    }
}

pub(super) async fn handle_client(
    ctx: ClientCtx,
    stream: Async<'static, UnixStream>,
    mut stall: StallTimer,
) -> anyhow::Result<()> {
    let (mut read, mut write) = stream.split();
    loop {
        let mut header = [0; HEADER_SIZE];
        match read.read_exact(&mut header).await {
            Ok(_) => (),
            Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(err) => return Err(err).context("error reading IPC header"),
        }

        let Some(frame) = read_frame(&mut read, &header).await? else {
            return Ok(());
        };

        if frame.msg_type == Some(MessageType::Subscribe) {
            let Subscriptions { applied, valid } = parse_subscriptions(&frame.payload);
            if !valid && applied.is_empty() {
                stall
                    .write_all(
                        &mut write,
                        &encode(MessageType::Subscribe, subscribe_reply(valid))?,
                    )
                    .await
                    .context("error writing IPC reply")?;
                continue;
            }
            let subscriptions = applied;
            refresh_event_state(&ctx).await;
            // Sway has no event queue: it appends to the client's write
            // buffer and drops the client past its size limit
            // (`sway/sway/ipc-server.c:946-955`). This bounded channel is
            // swayward's, and a full one also disconnects the client.
            let (events_tx, events_rx) = async_channel::bounded(4096);
            let (disconnect_tx, disconnect_rx) = async_channel::bounded(1);
            let id = ctx.next_event_stream_id.get();
            ctx.next_event_stream_id.set(id.wrapping_add(1));
            let tick = Rc::new(Cell::new(subscriptions.iter().any(|event| event == "tick")));
            ctx.event_streams.borrow_mut().push(EventStreamSender {
                id,
                events: events_tx,
                disconnect: disconnect_tx,
                tick: tick.clone(),
            });
            let registration = EventStreamRegistration {
                id,
                event_streams: ctx.event_streams.clone(),
            };
            for message in subscribe_messages(&subscriptions, valid)? {
                stall
                    .write_all(&mut write, &message)
                    .await
                    .context("error writing IPC reply")?;
            }
            return handle_event_stream_client(EventStreamClient {
                registration,
                events: events_rx,
                disconnect: disconnect_rx,
                read: Box::new(read),
                write: Box::new(write),
                subscriptions: subscriptions.into_iter().collect(),
                tick,
                stall,
                ctx: ctx.clone(),
            })
            .await;
        }

        let reply = request_reply(&ctx, &frame).await;
        stall
            .write_all(
                &mut write,
                &swayward_ipc::wire::encode_raw_bytes(frame.raw_type, &reply)?,
            )
            .await
            .context("error writing IPC reply")?;
    }
}

/// `IPC_SYNC`, `sway/include/ipc.h:20`. Not a `MessageType`: sway never
/// implemented it and only keeps the code reserved.
const IPC_SYNC: u32 = 11;

/// One decoded IPC request.
struct Frame {
    raw_type: u32,
    /// `None` for a request type this build does not model.
    msg_type: Option<MessageType>,
    payload: Vec<u8>,
}

/// Validate a filled header, or return `None` for the close sentinel.
///
/// Keep the raw type even if this build does not model it: sway answers
/// IPC_SYNC with {"success": false} (`sway/sway/ipc-server.c:919-924`) and
/// keeps the connection open for anything else (`ipc-server.c:927-929`).
fn decode_request_header(header: &[u8; HEADER_SIZE]) -> anyhow::Result<Option<(u32, u32)>> {
    if header == CLOSE_SENTINEL {
        return Ok(None);
    }
    let (raw_type, payload_len) = decode_header_raw(header).inspect_err(|_| {
        warn!(
            bytes = %header.iter().map(|byte| format!("{byte:02x}")).collect::<Vec<_>>().join(" "),
            ascii = %String::from_utf8_lossy(header),
            "invalid IPC header"
        );
    })?;
    let msg_type = MessageType::try_from(raw_type).ok();
    trace!(?msg_type, raw_type, payload_len, "received IPC request");
    if payload_len > MAX_PAYLOAD_SIZE {
        anyhow::bail!("IPC payload exceeds {MAX_PAYLOAD_SIZE} bytes");
    }
    Ok(Some((raw_type, payload_len)))
}

async fn read_frame(
    read: &mut (impl AsyncRead + Unpin),
    header: &[u8; HEADER_SIZE],
) -> anyhow::Result<Option<Frame>> {
    let Some((raw_type, payload_len)) = decode_request_header(header)? else {
        return Ok(None);
    };
    let mut payload = vec![0; payload_len as usize];
    read.read_exact(&mut payload)
        .await
        .context("error reading IPC payload")?;
    Ok(Some(Frame {
        raw_type,
        msg_type: MessageType::try_from(raw_type).ok(),
        payload,
    }))
}

/// The reply to one request, subscribe aside.
async fn request_reply(ctx: &ClientCtx, frame: &Frame) -> Vec<u8> {
    match frame.msg_type {
        Some(msg_type) => dispatch(ctx, msg_type, &frame.payload).await,
        // IPC_SYNC, sway/include/ipc.h:20: sway decided not to support it
        // and replies success:false rather than closing the socket.
        None if frame.raw_type == IPC_SYNC => br#"{"success": false}"#.to_vec(),
        None => br#"{"success":false,"error":"not implemented"}"#.to_vec(),
    }
}

/// sway replies `{"success": false}` to an unparseable or unsupported
/// subscribe and keeps the client, along with the masks it set before the bad
/// entry (`sway/sway/ipc-server.c:733-765`).
fn subscribe_reply(valid: bool) -> &'static str {
    if valid {
        r#"{"success": true}"#
    } else {
        r#"{"success": false}"#
    }
}

/// What sway writes back for an `IPC_SUBSCRIBE`: the reply, then the initial
/// tick when the client just subscribed to `tick`
/// (`sway/sway/ipc-server.c:770-784`).
fn subscribe_messages(applied: &[String], valid: bool) -> anyhow::Result<Vec<Vec<u8>>> {
    let mut messages = vec![encode(MessageType::Subscribe, subscribe_reply(valid))?];
    if valid && applied.iter().any(|event| event == "tick") {
        messages.push(encode_raw(SwayEventType::Tick as u32, FIRST_TICK)?);
    }
    Ok(messages)
}

pub(super) async fn refresh_event_state(ctx: &ClientCtx) {
    let (reply, receiver) = async_channel::bounded(1);
    if ctx
        .commands
        .send(CommandRequest {
            kind: RequestKind::RefreshEventState,
            reply,
        })
        .is_ok()
    {
        let _ = receiver.recv().await;
    }
}

/// Byte-identical to sway's initial tick, spaces included: it writes this as
/// a C string literal rather than serialising it
/// (`sway/sway/ipc-server.c:779-781`).
const FIRST_TICK: &str = r#"{"first": true, "payload": ""}"#;

/// A parsed `IPC_SUBSCRIBE` payload.
pub(super) struct Subscriptions {
    /// The event families up to the first unsupported entry. Sway sets each
    /// valid mask as it walks the array and keeps the ones it already set
    /// when it then rejects the request (`sway/sway/ipc-server.c:720-792`).
    pub(super) applied: Vec<String>,
    /// Whether every entry parsed and named a supported event family.
    pub(super) valid: bool,
}

pub(super) fn parse_subscriptions(payload: &[u8]) -> Subscriptions {
    // Parse as a JSON array of arbitrary values so non-string entries like
    // `["tick", 5]` still retain every valid subscription before the offending
    // element, matching sway's `json_object_array_get_idx` loop
    // (`sway/sway/ipc-server.c:720-792`).
    let Ok(requested) = serde_json::from_slice::<Vec<serde_json::Value>>(payload) else {
        return Subscriptions {
            applied: Vec::new(),
            valid: false,
        };
    };
    let mut applied = Vec::with_capacity(requested.len());
    for entry in requested {
        let Some(event) = entry.as_str() else {
            return Subscriptions {
                applied,
                valid: false,
            };
        };
        if matches!(
            event,
            "workspace"
                | "output"
                | "mode"
                | "shutdown"
                | "window"
                | "barconfig_update"
                | "bar_state_update"
                | "binding"
                | "tick"
                | "input"
        ) {
            applied.push(event.to_owned());
        } else {
            return Subscriptions {
                applied,
                valid: false,
            };
        }
    }
    Subscriptions {
        applied,
        valid: true,
    }
}

async fn handle_event_stream_client(client: EventStreamClient) -> anyhow::Result<()> {
    let EventStreamClient {
        registration: _registration,
        events,
        disconnect,
        mut read,
        mut write,
        mut subscriptions,
        tick,
        mut stall,
        ctx,
    } = client;
    let query_state = ctx.query_state.clone();

    enum StreamInput {
        Read(io::Result<usize>),
        Event(Event),
        Written(io::Result<usize>),
    }

    let mut write_buffer = Vec::new();
    let mut write_buffer_size = INITIAL_WRITE_BUFFER_SIZE;
    let mut header = [0; HEADER_SIZE];
    let mut header_filled = 0;
    // Keep partial bodies in the select loop too: a subscriber may stop
    // writing mid-request while its event backlog still needs servicing.
    let mut body: Option<(u32, Vec<u8>, usize)> = None;
    loop {
        let write_ready = if write_buffer.is_empty() {
            futures_util::future::Either::Left(futures_util::future::pending())
        } else {
            futures_util::future::Either::Right(stall.write(&mut write, &write_buffer))
        };
        let read_buffer = match &mut body {
            Some((_, buffer, filled)) => &mut buffer[*filled..],
            None => &mut header[header_filled..],
        };
        let input = select_biased! {
            _ = disconnect.recv().fuse() => return Ok(()),
            result = read.read(read_buffer).fuse() => StreamInput::Read(result),
            result = write_ready.fuse() => StreamInput::Written(result),
            result = events.recv().fuse() => match result {
                Ok(event) => StreamInput::Event(event),
                Err(_) => return Ok(()),
            },
        };
        let event = match input {
            StreamInput::Written(Ok(written)) => {
                write_buffer.drain(..written);
                continue;
            }
            StreamInput::Written(Err(error)) if error.kind() == io::ErrorKind::BrokenPipe => {
                return Ok(());
            }
            StreamInput::Written(Err(error)) => {
                return Err(error).context("error writing IPC event");
            }
            StreamInput::Read(Ok(0)) => return Ok(()),
            StreamInput::Read(Ok(bytes_read)) => {
                let (raw_type, payload) = if let Some((raw_type, payload, filled)) = body.take() {
                    let filled = filled + bytes_read;
                    if filled < payload.len() {
                        body = Some((raw_type, payload, filled));
                        continue;
                    }
                    (raw_type, payload)
                } else {
                    header_filled += bytes_read;
                    if header_filled < HEADER_SIZE {
                        continue;
                    }
                    header_filled = 0;
                    let Some((raw_type, payload_len)) = decode_request_header(&header)? else {
                        return Ok(());
                    };
                    if payload_len > 0 {
                        body = Some((raw_type, vec![0; payload_len as usize], 0));
                        continue;
                    }
                    (raw_type, Vec::new())
                };
                let frame = Frame {
                    raw_type,
                    msg_type: MessageType::try_from(raw_type).ok(),
                    payload,
                };
                // A subscribed connection stays a normal IPC connection in
                // sway: `IPC_SUBSCRIBE` only sets `subscribed_events` and the
                // client keeps being served by `ipc_client_handle_command`
                // (`sway/sway/ipc-server.c:730-784`). Answer queries and
                // commands here rather than dropping the client.
                let Some(MessageType::Subscribe) = frame.msg_type else {
                    let reply = request_reply(&ctx, &frame).await;
                    queue_ipc_message(
                        &mut write_buffer,
                        &mut write_buffer_size,
                        &swayward_ipc::wire::encode_raw_bytes(frame.raw_type, &reply)?,
                    )?;
                    continue;
                };
                let Subscriptions { applied, valid } = parse_subscriptions(&frame.payload);
                refresh_event_state(&ctx).await;
                let messages = subscribe_messages(&applied, valid)?;
                subscriptions.extend(applied);
                tick.set(subscriptions.contains("tick"));
                for message in messages {
                    queue_ipc_message(&mut write_buffer, &mut write_buffer_size, &message)?;
                }
                continue;
            }
            StreamInput::Read(Err(error)) => {
                return Err(error).context("error reading IPC event stream");
            }
            StreamInput::Event(event) => event,
        };
        // Sway builds the tick event with json-c
        // (`sway/sway/ipc-server.c:480-492,671-676`), which escapes the
        // payload but copies bytes at or above 0x80 unchanged, so a payload
        // that is not UTF-8 reaches subscribers byte for byte rather than
        // through serde.
        if let Event::Tick { payload, first } = &event {
            if subscriptions.contains("tick") {
                // Sway passes a NUL-terminated C string to `json_object_new_string`,
                // so any embedded NUL truncates the tick payload.
                let c_payload = payload.split(|&b| b == 0).next().unwrap_or(&[]);
                let mut json = format!(r#"{{ "first": {first}, "payload": ""#).into_bytes();
                json_escape_into(c_payload, &mut json);
                json.extend_from_slice(br#"" }"#);
                let buf = swayward_ipc::wire::encode_raw_bytes(SwayEventType::Tick as u32, &json)?;
                queue_ipc_message(&mut write_buffer, &mut write_buffer_size, &buf)?;
            }
            continue;
        }
        let Some((msg_type, payload)) = sway_event(event, &query_state.borrow()) else {
            continue;
        };
        if !subscriptions.contains(msg_type.subscription_name()) {
            continue;
        }
        let msg_type = msg_type as u32;
        let payload = serde_json::to_string(&payload).context("error formatting event")?;
        let buf = swayward_ipc::wire::encode_raw(msg_type, &payload)?;
        queue_ipc_message(&mut write_buffer, &mut write_buffer_size, &buf)?;
    }
}

/// Append `message` to a subscriber's write buffer, growing the nominal size
/// the way sway does (`sway/sway/ipc-server.c:946-955`): double until the
/// queued bytes fit, then disconnect if the size exceeds 4,000,000. Because
/// the size only takes power-of-two multiples of 128, the first size past
/// the limit is 4,194,304, so a client is dropped once about 2 MiB is queued,
/// not 4 MB. This matches sway on purpose.
pub(super) fn queue_ipc_message(
    buffer: &mut Vec<u8>,
    buffer_size: &mut usize,
    message: &[u8],
) -> anyhow::Result<()> {
    while buffer.len() + message.len() >= *buffer_size {
        *buffer_size *= 2;
    }
    if *buffer_size > MAX_WRITE_BUFFER_SIZE {
        anyhow::bail!("IPC client write buffer too big ({buffer_size}), disconnecting client");
    }
    buffer.extend_from_slice(message);
    Ok(())
}
