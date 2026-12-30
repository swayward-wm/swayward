use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use calloop::EventLoop;
use futures_util::task::noop_waker_ref;

use super::*;

struct IdleReader;

impl AsyncRead for IdleReader {
    fn poll_read(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        _: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        Poll::Pending
    }
}

struct TestWriter<F>(F);

impl<F: FnMut(&[u8]) -> Poll<io::Result<usize>> + Unpin> AsyncWrite for TestWriter<F> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        (self.0)(bytes)
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

fn subscriber(
    server: &IpcServer,
    event_loop: &LoopHandle<'static, State>,
    families: EventFamilies,
    write: impl FnMut(&[u8]) -> Poll<io::Result<usize>> + Unpin + 'static,
) -> impl Future<Output = anyhow::Result<()>> {
    let (events_tx, events) = async_channel::bounded(4096);
    let (disconnect_tx, disconnect) = async_channel::bounded(1);
    let id = server.next_event_stream_id.get();
    server.next_event_stream_id.set(id + 1);
    server.event_streams.borrow_mut().push(EventStreamSender {
        id,
        events: events_tx,
        disconnect: disconnect_tx,
        interest: Cell::new(families),
    });
    handle_event_stream_client(EventStreamClient {
        registration: EventStreamRegistration {
            id,
            event_streams: server.event_streams.clone(),
        },
        events,
        disconnect,
        read: Box::new(IdleReader),
        write: Box::new(TestWriter(write)),
        stall: StallTimer::new(
            event_loop.clone(),
            Rc::new(RefCell::new(Default::default())),
        ),
        ctx: ClientCtx {
            query_state: server.query_state.clone(),
            event_streams: server.event_streams.clone(),
            next_event_stream_id: server.next_event_stream_id.clone(),
            commands: server.commands.clone(),
        },
    })
}

#[test]
fn matching_subscribers_write_from_the_same_frame_allocation() {
    let event_loop = EventLoop::<State>::try_new().unwrap();
    let server = IpcServer::start_at(&event_loop.handle(), None).unwrap();
    let mut cx = Context::from_waker(noop_waker_ref());
    let mut uninterested = std::pin::pin!(subscriber(
        &server,
        &event_loop.handle(),
        EventFamilies::TICK,
        |_| panic!("unsubscribed frame reached the writer"),
    ));
    events::EVENT_FRAME_ENCODES.set(0);
    server.send_event(Event::OutputChanged);
    assert!(uninterested.as_mut().poll(&mut cx).is_pending());
    assert_eq!(events::EVENT_FRAME_ENCODES.get(), 0);

    let sinks = [(); 64].map(|()| Rc::new(Cell::new(std::ptr::null())));
    let mut clients = sinks.each_ref().map(|sink| {
        let sink = sink.clone();
        Box::pin(subscriber(
            &server,
            &event_loop.handle(),
            EventFamilies::OUTPUT,
            move |bytes| {
                sink.set(bytes.as_ptr());
                // Keep each client's buffer live while the other clients poll.
                Poll::Pending
            },
        ))
    });
    server.send_event(Event::OutputChanged);
    assert_eq!(
        events::EVENT_FRAME_ENCODES.get(),
        0,
        "encoded before dequeue"
    );
    for client in &mut clients {
        assert!(client.as_mut().poll(&mut cx).is_pending());
    }
    let first = sinks[0].get();
    assert!(!first.is_null(), "expected to attempt an event write");
    assert!(
        sinks.iter().all(|sink| sink.get() == first),
        "matching subscribers copied or re-encoded the same frame"
    );
    assert_eq!(events::EVENT_FRAME_ENCODES.get(), 1);
    assert!(uninterested.as_mut().poll(&mut cx).is_pending());
}

fn capturing_subscriber(
    server: &IpcServer,
    event_loop: &LoopHandle<'static, State>,
    families: EventFamilies,
) -> (
    Rc<RefCell<Vec<u8>>>,
    impl Future<Output = anyhow::Result<()>>,
) {
    let bytes = Rc::new(RefCell::new(Vec::new()));
    let captured = bytes.clone();
    let client = subscriber(server, event_loop, families, move |frame| {
        captured.borrow_mut().extend_from_slice(frame);
        Poll::Ready(Ok(frame.len()))
    });
    (bytes, client)
}

fn fixture_node() -> swayward_ipc::Node {
    use swayward_ipc::{Node, NodeBorder, NodeLayout, NodeProperties, NodeType};

    Node {
        id: 42,
        name: Some("one".into()),
        border: NodeBorder::Normal,
        current_border_width: 2,
        deco_rect: Default::default(),
        floating: None,
        floating_nodes: Vec::new(),
        focus: Vec::new(),
        focused: true,
        fullscreen_mode: 0,
        geometry: Default::default(),
        layout: NodeLayout::SplitH,
        marks: vec!["scratch".into()],
        nodes: Vec::new(),
        orientation: "horizontal".into(),
        percent: None,
        rect: Default::default(),
        scratchpad_state: None,
        sticky: false,
        node_type: NodeType::Workspace,
        urgent: false,
        window: None,
        window_rect: Default::default(),
        properties: NodeProperties::None {},
    }
}

fn expected_frame(event_type: u32, payload: &[u8]) -> Vec<u8> {
    [
        b"i3-ipc".as_slice(),
        &(payload.len() as u32).to_ne_bytes(),
        &(0x8000_0000 | event_type).to_ne_bytes(),
        payload,
    ]
    .concat()
}

#[test]
fn event_frames_are_wire_identical_across_subscriber_masks() {
    let event_loop = EventLoop::<State>::try_new().unwrap();
    let server = IpcServer::start_at(&event_loop.handle(), None).unwrap();
    let all = parse_subscriptions(
        br#"["workspace","output","mode","window","binding","shutdown","tick","input"]"#,
    )
    .applied;
    let (first, first_client) = capturing_subscriber(&server, &event_loop.handle(), all);
    let (second, second_client) = capturing_subscriber(
        &server,
        &event_loop.handle(),
        all.union(EventFamilies::BAR_STATE_UPDATE),
    );
    let mut clients = [Box::pin(first_client), Box::pin(second_client)];
    let mut cx = Context::from_waker(noop_waker_ref());
    let mut assert_event = |event, event_type, payload: &[u8]| {
        server.send_event(event);
        for client in &mut clients {
            assert!(client.as_mut().poll(&mut cx).is_pending());
        }
        let expected = expected_frame(event_type, payload);
        assert_eq!(first.take(), expected);
        assert_eq!(second.take(), expected);
    };

    let node = fixture_node();
    let expected_node = serde_json::to_value(&node).unwrap().to_string();
    let current = || Box::new(node.clone());
    for (event, change, old) in [
        (
            Event::WorkspaceEmptied { current: current() },
            "empty",
            "null",
        ),
        (
            Event::WorkspaceInitialized { current: current() },
            "init",
            "null",
        ),
        (
            Event::WorkspaceRenamed { current: current() },
            "rename",
            "null",
        ),
        (Event::WorkspaceMoved { current: current() }, "move", "null"),
        (
            Event::WorkspaceUrgencyChanged {
                id: 42,
                current: current(),
            },
            "urgent",
            "null",
        ),
        (
            Event::WorkspaceFocusChanged {
                old: Some(current()),
                current: current(),
            },
            "focus",
            expected_node.as_str(),
        ),
    ] {
        let expected = format!(r#"{{"change":"{change}","current":{expected_node},"old":{old}}}"#);
        assert_event(event, 0, expected.as_bytes());
    }
    assert_event(
        Event::WorkspaceReloaded,
        0,
        br#"{"change":"reload","current":null,"old":null}"#,
    );
    assert_event(Event::OutputChanged, 1, br#"{"change":"unspecified"}"#);
    assert_event(
        Event::BindingModeChanged {
            mode: "resize".into(),
            pango_markup: true,
        },
        2,
        br#"{"change":"resize","pango_markup":true}"#,
    );
    assert_event(
        Event::SwayWindowChanged {
            change: "title".into(),
            container: serde_json::json!({"id": 42}),
        },
        3,
        br#"{"change":"title","container":{"id":42}}"#,
    );
    server.query_state.borrow_mut().event_baseline_tree = Some(node);
    let expected_move = format!(r#"{{"change":"move","container":{expected_node}}}"#);
    assert_event(Event::WindowMoved { id: 42 }, 3, expected_move.as_bytes());
    assert_event(
        Event::SwayBinding {
            command: "focus left".into(),
            event_state_mask: vec!["Mod4".into()],
            input_codes: vec![43],
            input_code: 43,
            symbols: vec![],
            symbol: None,
            input_type: "keyboard".into(),
        },
        5,
        br#"{"binding":{"command":"focus left","event_state_mask":["Mod4"],"input_code":43,"input_codes":[43],"input_type":"keyboard","symbol":null,"symbols":[]},"change":"run"}"#,
    );
    assert_event(
        Event::Shutdown {
            reason: "exit".into(),
        },
        6,
        br#"{"change":"exit"}"#,
    );
    assert_event(
        Event::Tick {
            payload: b"/\n\xff\0ignored".to_vec(),
            first: false,
        },
        7,
        b"{ \"first\": false, \"payload\": \"\\/\\n\xff\" }",
    );
    assert_event(
        Event::SwayInputChanged {
            change: "added".into(),
            input: serde_json::json!({"identifier":"device"}),
        },
        21,
        br#"{"change":"added","input":{"identifier":"device"}}"#,
    );
}

#[test]
fn window_move_reads_the_baseline_when_each_subscriber_dequeues_it() {
    let event_loop = EventLoop::<State>::try_new().unwrap();
    let server = IpcServer::start_at(&event_loop.handle(), None).unwrap();
    let (first, first_client) =
        capturing_subscriber(&server, &event_loop.handle(), EventFamilies::WINDOW);
    let (second, second_client) =
        capturing_subscriber(&server, &event_loop.handle(), EventFamilies::WINDOW);
    let mut cx = Context::from_waker(noop_waker_ref());
    let node = fixture_node();
    let expected_node = serde_json::to_value(&node).unwrap().to_string();
    let expected_move = format!(r#"{{"change":"move","container":{expected_node}}}"#);

    server.query_state.borrow_mut().event_baseline_tree = Some(node);
    server.send_event(Event::WindowMoved { id: 42 });
    assert!(std::pin::pin!(first_client)
        .as_mut()
        .poll(&mut cx)
        .is_pending());
    server.query_state.borrow_mut().event_baseline_tree = None;
    assert!(std::pin::pin!(second_client)
        .as_mut()
        .poll(&mut cx)
        .is_pending());
    assert_eq!(first.take(), expected_frame(3, expected_move.as_bytes()));
    assert_eq!(
        second.take(),
        expected_frame(3, br#"{"change":"move","container":null}"#)
    );
}

#[test]
fn event_backlog_charges_full_frames_per_client_and_subtracts_partial_writes() {
    let event_loop = EventLoop::<State>::try_new().unwrap();
    let server = IpcServer::start_at(&event_loop.handle(), None).unwrap();
    let mut blocked = std::pin::pin!(subscriber(
        &server,
        &event_loop.handle(),
        EventFamilies::TICK,
        |_| Poll::Pending
    ));
    let mut wrote_one = false;
    let mut partial = std::pin::pin!(subscriber(
        &server,
        &event_loop.handle(),
        EventFamilies::TICK,
        move |_| {
            if std::mem::replace(&mut wrote_one, true) {
                Poll::Pending
            } else {
                Poll::Ready(Ok(1))
            }
        }
    ));
    let mut cx = Context::from_waker(noop_waker_ref());

    let event = Event::Tick {
        payload: vec![
            b'x';
            (1 << 20) - HEADER_SIZE - br#"{ "first": false, "payload": "" }"#.len()
        ],
        first: false,
    };
    server.send_event(event.clone());
    assert!(blocked.as_mut().poll(&mut cx).is_pending());
    assert!(partial.as_mut().poll(&mut cx).is_pending());
    server.send_event(event);
    // sway drops at 2 MiB, but the second client has written one byte.
    for overflow in [blocked.as_mut().poll(&mut cx), {
        assert!(partial.as_mut().poll(&mut cx).is_pending());
        server.send_event(Event::Tick {
            payload: vec![],
            first: false,
        });
        partial.as_mut().poll(&mut cx)
    }] {
        let Poll::Ready(Err(error)) = overflow else {
            panic!("client did not disconnect on write buffer overflow: {overflow:?}");
        };
        assert!(error
            .to_string()
            .contains("IPC client write buffer too big"));
    }
    assert_eq!(server.event_stream_count(), 0);
}
