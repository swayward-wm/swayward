#[test]
fn output_subscription_emits_exact_event() {
    let (mut fixture, socket) = ipc_fixture();
    fixture.add_output(1, (1280, 720));
    fixture.add_output(2, (1280, 720));
    let mut subscriber = UnixStream::connect(&socket).unwrap();
    subscriber
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, r#"["output"]"#).unwrap())
        .unwrap();
    let ((msg_type, payload), remainder) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, Vec::new());
    assert_eq!(msg_type, MessageType::Subscribe as u32);
    assert_eq!(payload, r#"{"success": true}"#);

    fixture.replace_outputs(vec![((0, 0), (1280, 720))]);
    let ((event_type, payload), remainder) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, remainder);
    assert_eq!(event_type, EVENT_OUTPUT);
    assert_eq!(
        serde_json::from_str::<Value>(&payload).unwrap(),
        serde_json::json!({"change": "unspecified"})
    );
    assert!(remainder.is_empty());
}

#[test]
fn output_event_is_not_sent_to_a_tick_only_subscriber() {
    let (mut fixture, socket) = ipc_fixture();
    fixture.add_output(1, (1280, 720));
    fixture.add_output(2, (1280, 720));
    let mut subscriber = UnixStream::connect(&socket).unwrap();
    subscriber
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, r#"["tick"]"#).unwrap())
        .unwrap();
    let ((_, _), remainder) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, Vec::new());
    let ((_, _), remainder) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, remainder);

    fixture.replace_outputs(vec![((0, 0), (1280, 720))]);
    send_tick_barrier(&mut fixture);
    let ((event_type, payload), remainder) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, remainder);
    assert_eq!(event_type, EVENT_TICK);
    assert_eq!(
        serde_json::from_str::<Value>(&payload).unwrap(),
        serde_json::json!({"first": false, "payload": "barrier"})
    );
    assert!(remainder.is_empty());
}

#[test]
fn shutdown_subscription_emits_exact_exit_event() {
    let (mut fixture, socket) = ipc_fixture();
    let mut subscriber = UnixStream::connect(&socket).unwrap();
    subscriber
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, r#"["shutdown"]"#).unwrap())
        .unwrap();
    let ((msg_type, payload), remainder) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, Vec::new());
    assert_eq!(msg_type, MessageType::Subscribe as u32);
    assert_eq!(payload, r#"{"success": true}"#);

    let outcome = crate::command::execute(fixture.niri_state(), "exit");
    assert!(outcome[0].success, "{outcome:?}");
    assert!(fixture.swayward().shutdown_requested);
    let ((event_type, payload), remainder) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, remainder);
    assert_eq!(event_type, EVENT_SHUTDOWN);
    assert_eq!(
        serde_json::from_str::<Value>(&payload).unwrap(),
        serde_json::json!({"change": "exit"})
    );
    assert!(remainder.is_empty());
}

#[test]
fn shutdown_event_is_not_sent_to_a_workspace_only_subscriber() {
    let (mut fixture, socket) = ipc_fixture();
    let mut subscriber = UnixStream::connect(&socket).unwrap();
    subscriber
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, r#"["workspace"]"#).unwrap())
        .unwrap();
    let ((_, _), remainder) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, Vec::new());
    assert!(remainder.is_empty());

    fixture.niri_state().request_stop("exit");
    for _ in 0..10 {
        fixture.dispatch();
    }
    subscriber.set_nonblocking(true).unwrap();
    let mut byte = [0];
    assert_eq!(
        subscriber.read(&mut byte).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn tick_subscription_emits_initial_event_before_real_ticks() {
    let (mut fixture, socket) = ipc_fixture();
    let mut subscriber = UnixStream::connect(&socket).unwrap();
    subscriber
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, r#"["tick"]"#).unwrap())
        .unwrap();

    let ((msg_type, payload), remainder) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, Vec::new());
    assert_eq!(msg_type, MessageType::Subscribe as u32);
    assert_eq!(payload, r#"{"success": true}"#);
    let ((event_type, payload), remainder) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, remainder);
    assert_eq!(event_type, EVENT_TICK);
    assert_eq!(
        serde_json::from_str::<Value>(&payload).unwrap(),
        serde_json::json!({"first": true, "payload": ""})
    );

    let mut sender = UnixStream::connect(&socket).unwrap();
    sender
        .write_all(&swayward_ipc::wire::encode(MessageType::SendTick, "ready").unwrap())
        .unwrap();
    let (reply_type, payload) = read_ipc_reply(&mut fixture, &mut sender);
    assert_eq!(reply_type, MessageType::SendTick as u32);
    // Sway sends this as a 17-byte C string literal, space included
    // (`sway/sway/ipc-server.c`, IPC_SEND_TICK).
    assert_eq!(payload, r#"{"success": true}"#);
    assert_eq!(payload.len(), 17, "sway writes exactly 17 bytes here");
    let ((event_type, payload), remainder) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, remainder);
    assert_eq!(event_type, EVENT_TICK);
    assert_eq!(
        serde_json::from_str::<Value>(&payload).unwrap(),
        serde_json::json!({"first": false, "payload": "ready"})
    );
    assert!(remainder.is_empty());
}

#[test]
fn subscribing_to_tick_on_an_existing_subscription_emits_first_tick() {
    let (mut fixture, socket) = ipc_fixture();
    let mut subscriber = UnixStream::connect(&socket).unwrap();
    subscriber
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, r#"["workspace"]"#).unwrap())
        .unwrap();
    let _ = read_ipc_reply(&mut fixture, &mut subscriber);

    subscriber
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, r#"["tick"]"#).unwrap())
        .unwrap();
    let ((reply_type, reply), remainder) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, Vec::new());
    assert_eq!(reply_type, MessageType::Subscribe as u32);
    assert_eq!(reply, r#"{"success": true}"#);
    let ((event_type, payload), _) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, remainder);
    assert_eq!(event_type, EVENT_TICK);
    assert_eq!(
        serde_json::from_str::<Value>(&payload).unwrap(),
        serde_json::json!({"first": true, "payload": ""})
    );
}

#[test]
fn non_tick_subscription_does_not_emit_an_initial_tick() {
    let (mut fixture, socket) = ipc_fixture();
    let mut subscriber = UnixStream::connect(&socket).unwrap();
    subscriber
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, r#"["workspace"]"#).unwrap())
        .unwrap();

    let ((msg_type, payload), remainder) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, Vec::new());
    assert_eq!(msg_type, MessageType::Subscribe as u32);
    assert_eq!(payload, r#"{"success": true}"#);
    fixture
        .swayward()
        .ipc_server
        .as_ref()
        .unwrap()
        .send_event(swayward_ipc::legacy::Event::WorkspaceReloaded);
    let ((event_type, payload), remainder) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, remainder);
    assert_eq!(event_type, EVENT_WORKSPACE);
    assert_eq!(
        serde_json::from_str::<Value>(&payload).unwrap(),
        serde_json::json!({"change": "reload", "old": null, "current": null})
    );
    assert!(remainder.is_empty());
}

#[test]
fn partial_event_stream_header_survives_an_interleaved_event() {
    let (mut fixture, socket) = ipc_fixture();
    let mut subscriber = UnixStream::connect(&socket).unwrap();
    subscriber
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, r#"["workspace"]"#).unwrap())
        .unwrap();
    let _ = read_ipc_reply(&mut fixture, &mut subscriber);

    let request = swayward_ipc::wire::encode(MessageType::GetVersion, "").unwrap();
    subscriber.write_all(&request[..7]).unwrap();
    fixture.dispatch();
    fixture
        .swayward()
        .ipc_server
        .as_ref()
        .unwrap()
        .send_event(swayward_ipc::legacy::Event::WorkspaceReloaded);
    let (event_type, _) = read_ipc_reply(&mut fixture, &mut subscriber);
    assert_eq!(event_type, EVENT_WORKSPACE);

    subscriber.write_all(&request[7..]).unwrap();
    let (reply_type, payload) = read_ipc_reply(&mut fixture, &mut subscriber);
    assert_eq!(reply_type, MessageType::GetVersion as u32);
    assert_eq!(
        serde_json::from_str::<Value>(&payload).unwrap()["variant"],
        "swayward"
    );
}

#[test]
fn partial_event_stream_body_survives_an_interleaved_event() {
    let (mut fixture, socket) = ipc_fixture();
    let mut subscriber = UnixStream::connect(&socket).unwrap();
    subscriber
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, r#"["workspace"]"#).unwrap())
        .unwrap();
    let _ = read_ipc_reply(&mut fixture, &mut subscriber);

    let request = swayward_ipc::wire::encode(MessageType::RunCommand, "nop").unwrap();
    let split = swayward_ipc::wire::HEADER_SIZE + 1;
    subscriber.write_all(&request[..split]).unwrap();
    fixture.dispatch();
    fixture
        .swayward()
        .ipc_server
        .as_ref()
        .unwrap()
        .send_event(swayward_ipc::legacy::Event::WorkspaceReloaded);
    let (event_type, payload) = read_ipc_reply(&mut fixture, &mut subscriber);
    assert_eq!(event_type, EVENT_WORKSPACE);
    assert_eq!(
        serde_json::from_str::<Value>(&payload).unwrap()["change"],
        "reload"
    );

    subscriber.write_all(&request[split..]).unwrap();
    let (reply_type, payload) = read_ipc_reply(&mut fixture, &mut subscriber);
    assert_eq!(reply_type, MessageType::RunCommand as u32);
    assert_eq!(
        serde_json::from_str::<Value>(&payload).unwrap(),
        serde_json::json!([{"success": true}])
    );
}

#[test]
fn disconnected_event_subscribers_are_removed_without_an_event() {
    let (mut fixture, socket) = ipc_fixture();

    for clean_disconnect in [true, false] {
        let mut subscriber = UnixStream::connect(&socket).unwrap();
        subscriber
            .write_all(
                &swayward_ipc::wire::encode(MessageType::Subscribe, r#"["output"]"#).unwrap(),
            )
            .unwrap();
        let _ = read_ipc_reply(&mut fixture, &mut subscriber);
        assert_eq!(
            fixture
                .swayward()
                .ipc_server
                .as_ref()
                .unwrap()
                .event_stream_count(),
            1
        );

        if clean_disconnect {
            subscriber
                .write_all(swayward_ipc::wire::CLOSE_SENTINEL)
                .unwrap();
        }
        drop(subscriber);
        let deadline = Instant::now() + Duration::from_secs(1);
        while fixture
            .swayward()
            .ipc_server
            .as_ref()
            .unwrap()
            .event_stream_count()
            != 0
            && Instant::now() < deadline
        {
            fixture.dispatch();
        }

        assert_eq!(
            fixture
                .swayward()
                .ipc_server
                .as_ref()
                .unwrap()
                .event_stream_count(),
            0,
            "subscriber must be removed after clean_disconnect={clean_disconnect}"
        );
    }
}

#[test]
fn event_queue_overflow_removes_a_non_reading_subscriber() {
    let (mut fixture, socket) = ipc_fixture();
    let mut subscriber = UnixStream::connect(&socket).unwrap();
    subscriber
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, r#"["output"]"#).unwrap())
        .unwrap();
    let _ = read_ipc_reply(&mut fixture, &mut subscriber);

    let server = fixture.swayward().ipc_server.as_ref().unwrap();
    assert_eq!(server.event_stream_count(), 1);
    for _ in 0..4097 {
        fixture.swayward().ipc_output_changed();
    }
    assert_eq!(
        fixture
            .swayward()
            .ipc_server
            .as_ref()
            .unwrap()
            .event_stream_count(),
        0
    );
}

#[test]
fn non_reading_event_subscriber_is_disconnected_without_blocking_ipc() {
    let (mut fixture, socket) = ipc_fixture();
    let mut subscriber = UnixStream::connect(&socket).unwrap();
    subscriber
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, r#"["tick"]"#).unwrap())
        .unwrap();
    let (_, reply) = read_ipc_reply(&mut fixture, &mut subscriber);
    assert_eq!(reply, r#"{"success": true}"#);

    let payload = "x".repeat(1024 * 1024);
    for _ in 0..4 {
        fixture.swayward().ipc_server.as_ref().unwrap().send_event(
            swayward_ipc::legacy::Event::Tick {
                payload: payload.as_bytes().to_vec(),
                first: false,
            },
        );
        fixture.dispatch();
    }

    subscriber.set_nonblocking(true).unwrap();
    let deadline = Instant::now() + Duration::from_secs(1);
    let mut buffer = [0; 64 * 1024];
    loop {
        fixture.dispatch();
        match subscriber.read(&mut buffer) {
            Ok(0) => break,
            Ok(_) => (),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(Instant::now() < deadline, "subscriber was not disconnected");
            }
            Err(error) => panic!("error reading subscriber: {error}"),
        }
    }

    let mut liveness = UnixStream::connect(&socket).unwrap();
    let reply = query_ipc(&mut fixture, &mut liveness, MessageType::GetVersion);
    assert_eq!(reply["variant"], "swayward");
}

#[test]
fn stalled_event_stream_body_still_enforces_the_write_buffer_limit() {
    let (mut fixture, socket) = ipc_fixture();
    let mut subscriber = UnixStream::connect(&socket).unwrap();
    subscriber
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, r#"["tick"]"#).unwrap())
        .unwrap();
    let ((_, _), remainder) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, Vec::new());
    let ((event_type, _), _) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, remainder);
    assert_eq!(event_type, EVENT_TICK);
    assert_eq!(event_stream_count(&mut fixture), 1);

    let request = swayward_ipc::wire::encode(MessageType::RunCommand, "nop").unwrap();
    subscriber
        .write_all(&request[..swayward_ipc::wire::HEADER_SIZE])
        .unwrap();
    fixture.dispatch();

    // With no socket reads, exceed the 2 MiB write buffer well before the
    // 4,096-event channel could fill. Dispatch after each event so the client
    // has a chance to move it from the channel to the write buffer.
    for _ in 0..128 {
        fixture.swayward().ipc_server.as_ref().unwrap().send_event(
            swayward_ipc::legacy::Event::Tick {
                payload: vec![b'x'; 32 * 1024],
                first: false,
            },
        );
        fixture.dispatch();
        if event_stream_count(&mut fixture) == 0 {
            break;
        }
    }
    assert_eq!(
        event_stream_count(&mut fixture),
        0,
        "subscriber was not disconnected"
    );

    // Only start reading after the server has closed. Drain bytes already
    // written to the kernel until EOF, with a timeout in case the fd leaked.
    subscriber.set_nonblocking(false).unwrap();
    subscriber
        .set_read_timeout(Some(Duration::from_secs(1)))
        .unwrap();
    std::io::copy(&mut subscriber, &mut std::io::sink()).unwrap();
}

/// Connect a client whose socket is already full of unread tick events, so
/// further writes block, far below the write-buffer limit.
fn stalled_tick_subscriber(timeout_ms: Option<u32>) -> (Fixture, std::path::PathBuf, UnixStream) {
    let (mut fixture, socket) = ipc_fixture_with_config(swayward_config::Config {
        ipc_kill_timeout_ms: timeout_ms,
        ..Default::default()
    });
    let mut subscriber = UnixStream::connect(&socket).unwrap();
    subscriber
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, r#"["tick"]"#).unwrap())
        .unwrap();
    let (_, reply) = read_ipc_reply(&mut fixture, &mut subscriber);
    assert_eq!(reply, r#"{"success": true}"#);
    let payload = "x".repeat(1024 * 1024);
    fixture
        .swayward()
        .ipc_server
        .as_ref()
        .unwrap()
        .send_event(swayward_ipc::legacy::Event::Tick {
            payload: payload.into_bytes(),
            first: false,
        });
    fixture.dispatch();
    (fixture, socket, subscriber)
}

fn event_stream_count(fixture: &mut Fixture) -> usize {
    let server = fixture.swayward().ipc_server.as_ref().unwrap();
    server.event_stream_count()
}

/// `Fixture::dispatch` runs the server's loop only when its fd is readable,
/// which an expired timer does not make it.
fn dispatch_with_timers(fixture: &mut Fixture) {
    fixture.dispatch();
    fixture.state.server.dispatch();
}

fn dispatch_for(fixture: &mut Fixture, duration: Duration) {
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        dispatch_with_timers(fixture);
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn ipc_kill_timeout_disconnects_a_stalled_subscriber() {
    let (mut fixture, socket, mut subscriber) = stalled_tick_subscriber(Some(300));
    assert_eq!(event_stream_count(&mut fixture), 1, "dropped too early");

    // Same 600 ms budget as before, but stop as soon as the subscriber is gone
    // instead of always burning the whole window.
    let deadline = Instant::now() + Duration::from_millis(600);
    while event_stream_count(&mut fixture) != 0 {
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "stalled subscriber was still connected after the kill timeout"
        );
        dispatch_with_timers(&mut fixture);
        std::thread::sleep(remaining.min(Duration::from_millis(5)));
    }
    assert_eq!(event_stream_count(&mut fixture), 0);
    // Flush one more dispatch so calloop's deferred `LoopHandle::remove` drops
    // the server-side `UnixStream` fd and delivers EOF to `read_to_end`.
    dispatch_with_timers(&mut fixture);
    // The kernel still delivers what was queued, then EOF.
    subscriber
        .set_read_timeout(Some(Duration::from_secs(1)))
        .unwrap();
    subscriber.read_to_end(&mut Vec::new()).unwrap();

    let mut liveness = UnixStream::connect(&socket).unwrap();
    let reply = query_ipc(&mut fixture, &mut liveness, MessageType::GetVersion);
    assert_eq!(reply["variant"], "swayward");
}

#[test]
fn stalled_subscriber_stays_connected_without_ipc_kill_timeout() {
    // Sway has no timeout, only the write-buffer limit.
    let (mut fixture, _socket, _subscriber) = stalled_tick_subscriber(None);
    dispatch_for(&mut fixture, Duration::from_millis(600));
    assert_eq!(event_stream_count(&mut fixture), 1);
}

#[test]
fn ipc_kill_timeout_spares_a_slow_reader_that_makes_progress() {
    let (mut fixture, _socket, mut subscriber) = stalled_tick_subscriber(Some(400));
    let mut buffer = vec![0; 128 * 1024];
    // Longer than the timeout in total, while the socket is still full.
    for _ in 0..5 {
        dispatch_for(&mut fixture, Duration::from_millis(150));
        assert!(subscriber.read(&mut buffer).unwrap() > 0);
    }
    dispatch_with_timers(&mut fixture);
    assert_eq!(event_stream_count(&mut fixture), 1);
}

#[test]
fn ipc_kill_timeout_disconnects_a_client_that_never_reads_replies() {
    let (mut fixture, socket) = ipc_fixture_with_config(swayward_config::Config {
        ipc_kill_timeout_ms: Some(200),
        ..Default::default()
    });
    let mut client = UnixStream::connect(&socket).unwrap();
    client.set_nonblocking(true).unwrap();
    let request = swayward_ipc::wire::encode(MessageType::GetVersion, "").unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    // Once the replies fill the socket, the server stops reading requests
    // too. Only a disconnect turns the full socket into a write error.
    loop {
        assert!(Instant::now() < deadline, "client was not disconnected");
        match client.write(&request) {
            Ok(_) => (),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(_) => break,
        }
        dispatch_with_timers(&mut fixture);
    }
}

#[test]
fn event_subscription_does_not_block_a_concurrent_query() {
    let (mut fixture, socket) = ipc_fixture();
    let mut subscriber = UnixStream::connect(&socket).unwrap();
    let mut query = UnixStream::connect(&socket).unwrap();
    subscriber
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, r#"["workspace"]"#).unwrap())
        .unwrap();
    query
        .write_all(&swayward_ipc::wire::encode(MessageType::GetVersion, "").unwrap())
        .unwrap();

    let (msg_type, payload) = read_ipc_reply(&mut fixture, &mut subscriber);
    assert_eq!(msg_type, MessageType::Subscribe as u32);
    assert_eq!(payload, r#"{"success": true}"#);

    let (msg_type, payload) = read_ipc_reply(&mut fixture, &mut query);
    assert_eq!(msg_type, MessageType::GetVersion as u32);
    assert_eq!(
        serde_json::from_str::<Value>(&payload).unwrap()["variant"],
        "swayward"
    );
}

#[test]
fn send_tick_preserves_raw_payload_bytes_like_sway() {
    let (mut fixture, socket) = ipc_fixture();
    let mut subscriber = UnixStream::connect(&socket).unwrap();
    subscriber
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, r#"["tick"]"#).unwrap())
        .unwrap();
    let ((_, _), remainder) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, Vec::new());
    let ((_, _), remainder) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, remainder); // initial tick
    assert!(remainder.is_empty());

    let mut command = UnixStream::connect(socket).unwrap();
    command
        .write_all(
            &swayward_ipc::wire::encode_raw_bytes(MessageType::SendTick as u32, b"\xff").unwrap(),
        )
        .unwrap();
    let (_, reply) = read_ipc_reply(&mut fixture, &mut command);
    assert_eq!(reply, r#"{"success": true}"#);

    let ((event_type, tick), remainder) =
        read_ipc_frame_bytes(&mut fixture, &mut subscriber, Vec::new());
    assert_eq!(event_type, EVENT_TICK);
    assert_eq!(tick, b"{ \"first\": false, \"payload\": \"\xff\" }");
    assert!(remainder.is_empty());
}

#[test]
fn send_tick_escapes_the_payload_like_json_c() {
    // Sway builds the tick event with json-c
    // (`sway/sway/ipc-server.c:480-492`), which escapes `"`, `\`, `/` and the
    // control characters, so a payload cannot break out of the JSON string.
    let (mut fixture, socket) = ipc_fixture();
    let mut subscriber = UnixStream::connect(&socket).unwrap();
    subscriber
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, r#"["tick"]"#).unwrap())
        .unwrap();
    let ((_, _), remainder) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, Vec::new());
    let ((_, _), mut remainder) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, remainder); // initial tick

    let mut command = UnixStream::connect(&socket).unwrap();
    let cases = [
        (r#"a"b"#, r#"a\"b"#),
        ("a\\b", r"a\\b"),
        ("a/b", r"a\/b"),
        ("a\nb", r"a\nb"),
        ("a\rb", r"a\rb"),
        ("a\tb", r"a\tb"),
        ("a\u{8}\u{c}b", r"a\b\fb"),
        ("a\u{1}\u{1f}b", r"a\u0001\u001fb"),
        (r#"","first":true,"x":""#, r#"\",\"first\":true,\"x\":\""#),
    ];
    for (payload, escaped) in cases {
        command
            .write_all(&swayward_ipc::wire::encode(MessageType::SendTick, payload).unwrap())
            .unwrap();
        let (_, reply) = read_ipc_reply(&mut fixture, &mut command);
        assert_eq!(reply, r#"{"success": true}"#);

        let ((event_type, tick), rest) =
            read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, remainder);
        remainder = rest;
        assert_eq!(event_type, EVENT_TICK);
        assert_eq!(
            tick,
            format!(r#"{{ "first": false, "payload": "{escaped}" }}"#)
        );
        assert_eq!(
            serde_json::from_str::<Value>(&tick).unwrap(),
            serde_json::json!({"first": false, "payload": payload}),
            "tick for {payload:?} must decode to the exact payload"
        );
    }
    assert!(remainder.is_empty());
}

#[test]
fn send_tick_escapes_quotes_around_raw_payload_bytes() {
    // A payload that is both invalid UTF-8 and quoted must keep its raw bytes
    // and still produce parseable JSON.
    let (mut fixture, socket) = ipc_fixture();
    let mut subscriber = UnixStream::connect(&socket).unwrap();
    subscriber
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, r#"["tick"]"#).unwrap())
        .unwrap();
    let ((_, _), remainder) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, Vec::new());
    let ((_, _), remainder) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, remainder); // initial tick
    assert!(remainder.is_empty());

    let mut command = UnixStream::connect(socket).unwrap();
    command
        .write_all(
            &swayward_ipc::wire::encode_raw_bytes(MessageType::SendTick as u32, b"\xff\"}\n")
                .unwrap(),
        )
        .unwrap();
    let (_, reply) = read_ipc_reply(&mut fixture, &mut command);
    assert_eq!(reply, r#"{"success": true}"#);

    let ((event_type, tick), remainder) =
        read_ipc_frame_bytes(&mut fixture, &mut subscriber, Vec::new());
    assert_eq!(event_type, EVENT_TICK);
    assert_eq!(tick, b"{ \"first\": false, \"payload\": \"\xff\\\"}\\n\" }");
    assert!(remainder.is_empty());
    // Everything but the raw byte is valid JSON with the exact payload back.
    let parseable = String::from_utf8(
        tick.into_iter()
            .filter(|byte| *byte != 0xff)
            .collect::<Vec<_>>(),
    )
    .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&parseable).unwrap(),
        serde_json::json!({"first": false, "payload": "\"}\n"})
    );
}

#[test]
fn invalid_utf8_command_error_escapes_quotes() {
    // Sway formats the command into the error and hands the result to json-c
    // (`sway/sway/commands.c:255-262`), so a quote in a payload that is not
    // UTF-8 is escaped while the raw byte survives.
    let (mut fixture, socket) = ipc_fixture();
    let mut stream = UnixStream::connect(socket).unwrap();
    stream
        .write_all(
            &swayward_ipc::wire::encode_raw_bytes(MessageType::RunCommand as u32, b"\xff\"")
                .unwrap(),
        )
        .unwrap();

    let ((msg_type, reply), remainder) =
        read_ipc_frame_bytes(&mut fixture, &mut stream, Vec::new());
    assert_eq!(msg_type, MessageType::RunCommand as u32);
    assert_eq!(
        reply,
        b"[ { \"success\": false, \"parse_error\": true, \"error\": \"Unknown\\/invalid command '\xff\\\"'\" } ]"
    );
    assert!(remainder.is_empty());
}

#[test]
fn send_tick_truncates_payload_at_first_nul_like_sway() {
    let (mut fixture, socket) = ipc_fixture();
    let mut subscriber = UnixStream::connect(&socket).unwrap();
    subscriber
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, r#"["tick"]"#).unwrap())
        .unwrap();
    let ((_, reply), remainder) = read_ipc_frame_bytes(&mut fixture, &mut subscriber, Vec::new());
    assert_eq!(reply, br#"{"success": true}"#);
    let ((_, first), remainder) = read_ipc_frame_bytes(&mut fixture, &mut subscriber, remainder);
    assert_eq!(first, br#"{"first": true, "payload": ""}"#);
    assert!(remainder.is_empty());

    let mut sender = UnixStream::connect(&socket).unwrap();
    sender
        .write_all(
            &swayward_ipc::wire::encode_raw_bytes(MessageType::SendTick as u32, b"before\0after")
                .unwrap(),
        )
        .unwrap();
    let ((_, ack), sender_rem) = read_ipc_frame_bytes(&mut fixture, &mut sender, Vec::new());
    assert_eq!(ack, br#"{"success": true}"#);
    assert!(sender_rem.is_empty());

    let ((event_type, tick), remainder) =
        read_ipc_frame_bytes(&mut fixture, &mut subscriber, Vec::new());
    assert_eq!(event_type, EVENT_TICK);
    assert_eq!(tick, br#"{ "first": false, "payload": "before" }"#);
    assert!(remainder.is_empty());
}

#[test]
fn rejected_mixed_type_subscribe_keeps_tick_prefix_and_skips_initial_tick() {
    let (mut fixture, socket) = ipc_fixture();
    let mut subscriber = UnixStream::connect(&socket).unwrap();
    subscriber
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, r#"["tick", 5]"#).unwrap())
        .unwrap();
    let ((_, reply), remainder) = read_ipc_frame_bytes(&mut fixture, &mut subscriber, Vec::new());
    assert_eq!(reply, br#"{"success": false}"#);
    assert!(remainder.is_empty());

    // No initial tick is sent after a failed subscribe, but later ticks arrive.
    let mut sender = UnixStream::connect(&socket).unwrap();
    sender
        .write_all(&swayward_ipc::wire::encode(MessageType::SendTick, "later").unwrap())
        .unwrap();
    let ((_, ack), sender_rem) = read_ipc_frame_bytes(&mut fixture, &mut sender, Vec::new());
    assert_eq!(ack, br#"{"success": true}"#);
    assert!(sender_rem.is_empty());

    let ((event_type, tick), remainder) =
        read_ipc_frame_bytes(&mut fixture, &mut subscriber, Vec::new());
    assert_eq!(event_type, EVENT_TICK);
    assert_eq!(tick, br#"{ "first": false, "payload": "later" }"#);
    assert!(remainder.is_empty());
}

#[test]
fn ticks_do_not_fill_non_tick_subscriber_queues() {
    let (mut fixture, socket) = ipc_fixture();
    let mut subscriber = UnixStream::connect(&socket).unwrap();
    subscriber
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, r#"["workspace"]"#).unwrap())
        .unwrap();
    let _ = read_ipc_reply(&mut fixture, &mut subscriber);
    let mut command = UnixStream::connect(socket).unwrap();
    for _ in 0..4100 {
        command
            .write_all(&swayward_ipc::wire::encode(MessageType::SendTick, "barrier").unwrap())
            .unwrap();
        let _ = read_ipc_reply(&mut fixture, &mut command);
    }
    assert_eq!(
        fixture
            .swayward()
            .ipc_server
            .as_ref()
            .unwrap()
            .event_stream_count(),
        1
    );
}

#[test]
fn a_later_tick_subscription_receives_send_tick() {
    // SEND_TICK queues only for tick subscribers, so a client that adds
    // `tick` to an existing subscription must start receiving ticks
    // (sway checks the client's current subscriptions on every event,
    // sway/sway/ipc-server.c:671-676).
    let (mut fixture, socket) = ipc_fixture();
    let mut subscriber = UnixStream::connect(&socket).unwrap();
    subscriber
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, r#"["workspace"]"#).unwrap())
        .unwrap();
    let ((_, reply), remainder) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, Vec::new());
    assert_eq!(reply, r#"{"success": true}"#);
    subscriber
        .write_all(&swayward_ipc::wire::encode(MessageType::Subscribe, r#"["tick"]"#).unwrap())
        .unwrap();
    let ((_, reply), remainder) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, remainder);
    assert_eq!(reply, r#"{"success": true}"#);
    let ((_, first), remainder) =
        read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, remainder);
    assert_eq!(first, r#"{"first": true, "payload": ""}"#);

    let mut command = UnixStream::connect(socket).unwrap();
    command
        .write_all(&swayward_ipc::wire::encode(MessageType::SendTick, "later").unwrap())
        .unwrap();
    let (_, reply) = read_ipc_reply(&mut fixture, &mut command);
    assert_eq!(reply, r#"{"success": true}"#);
    let ((kind, tick), _) = read_ipc_reply_with_remainder(&mut fixture, &mut subscriber, remainder);
    assert_eq!(kind, (1 << 31) | 7);
    assert_eq!(tick, r#"{ "first": false, "payload": "later" }"#);
}
