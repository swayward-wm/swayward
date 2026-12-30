use std::os::unix::fs::FileTypeExt as _;

use super::transport::{queue_ipc_message, socket_dir_from};
use super::*;

#[test]
fn test_socket_paths_are_unique_and_avoid_tmpfs() {
    let first = test_socket_path("socket");
    let second = test_socket_path("socket");
    assert_ne!(first, second);
    assert_eq!(first.parent(), Some(std::path::Path::new("/var/tmp")));
}

#[test]
fn default_socket_path_uses_runtime_dir_and_falls_back_to_tmp() {
    let runtime = PathBuf::from("/run/user/1234");
    assert_eq!(socket_dir_from(Some(runtime.clone())), runtime);
    // Sway also falls back to /tmp without XDG_RUNTIME_DIR
    // (`sway/sway/ipc-server.c:136-139`).
    assert_eq!(socket_dir_from(None), env::temp_dir());
    assert_eq!(
        default_socket_path(runtime, OsStr::new("wayland-7"), 42, 3),
        PathBuf::from("/run/user/1234/swayward-ipc.wayland-7.42.3.sock")
    );
}

#[test]
fn socket_path_honors_only_a_nonexistent_swaysock() {
    let root = test_socket_path("socket-path");
    let requested = root.join("requested.sock");
    let fallback = root.join("fallback.sock");
    std::fs::create_dir_all(&root).unwrap();

    assert_eq!(
        select_socket_path(fallback.clone(), Some(requested.clone())),
        requested
    );
    let occupied = UnixListener::bind(&requested).unwrap();
    assert_eq!(
        select_socket_path(fallback.clone(), Some(requested.clone())),
        fallback
    );
    assert!(UnixStream::connect(&requested).is_ok());

    drop(occupied);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn binding_removes_a_stale_socket_and_drop_cleans_up() {
    let root = test_socket_path("stale-socket");
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("ipc.sock");
    drop(UnixListener::bind(&path).unwrap());

    let event_loop = calloop::EventLoop::<State>::try_new().unwrap();
    let server = IpcServer::start_at(&event_loop.handle(), Some(path.clone())).unwrap();
    assert!(path.metadata().unwrap().file_type().is_socket());
    drop(server);
    assert!(!path.exists());

    let server = IpcServer::start_at(&event_loop.handle(), Some(path.clone())).unwrap();
    assert!(path.metadata().unwrap().file_type().is_socket());
    drop(server);
    assert!(!path.exists());

    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn overlong_socket_path_fails_instead_of_truncating() {
    let root = test_socket_path("overlong-socket");
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("x".repeat(108));
    assert!(bind_listener(&path).is_err());
    assert!(!path.exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn write_buffer_matches_sways_doubling_limit() {
    // Sway doubles from 128 until the queue fits and drops the client once
    // the size passes 4e6 (`sway/sway/ipc-server.c:946-955`), so the last
    // accepted queue is 2 MiB minus one byte.
    let queue = |bytes: usize| {
        let mut buffer = Vec::new();
        let mut size = INITIAL_WRITE_BUFFER_SIZE;
        queue_ipc_message(&mut buffer, &mut size, &vec![0; bytes]).map(|()| buffer.len())
    };
    assert_eq!(queue(2_097_151).unwrap(), 2_097_151);
    assert!(queue(2_097_152).is_err());

    // Growth is incremental: small messages accumulate until the same limit.
    let mut buffer = Vec::new();
    let mut size = INITIAL_WRITE_BUFFER_SIZE;
    for _ in 0..2_047 {
        queue_ipc_message(&mut buffer, &mut size, &[0; 1024]).unwrap();
    }
    queue_ipc_message(&mut buffer, &mut size, &[0; 1023]).unwrap();
    assert!(queue_ipc_message(&mut buffer, &mut size, &[0]).is_err());
}

/// Any `accept` failure, such as running out of file descriptors, must leave
/// the event loop running: an error returned from the source panics the
/// compositor. A connected socket is not a listener, so every `accept` on it
/// fails, and it stays readable once its peer is gone.
#[test]
fn a_failing_accept_keeps_the_event_loop_running() {
    let (socket, peer) = UnixStream::pair().unwrap();
    drop(peer);
    let listener = UnixListener::from(std::os::fd::OwnedFd::from(socket));
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );

    let mut fixture = crate::tests::fixture::Fixture::new();
    let event_loop = fixture.swayward().event_loop.clone();
    accept_clients(&event_loop, listener, UnixListener::accept).unwrap();
    // The fixture nests the compositor's event loop in its own.
    for _ in 0..3 {
        fixture.dispatch();
    }
}

#[test]
fn a_failing_accept_backs_off_and_recovers() {
    let path = test_socket_path("accept-backoff");
    let listener = bind_listener(&path).unwrap();
    let _client = UnixStream::connect(&path).unwrap();
    std::fs::remove_file(path).unwrap();

    let mut fixture = crate::tests::fixture::Fixture::new();
    let server = &mut fixture.state.server;
    let attempts = Rc::new(RefCell::new(Vec::new()));
    let observed = attempts.clone();
    accept_clients(&server.event_loop.handle(), listener, move |socket| {
        let mut observed = observed.borrow_mut();
        // Keep the real connection pending until two attempts have failed.
        let result = if observed.len() < 2 {
            Err(Errno::MFILE.into())
        } else {
            socket.accept()
        };
        observed.push((Instant::now(), result.is_ok()));
        result
    })
    .unwrap();

    let deadline = Instant::now() + Duration::from_secs(2);
    while attempts.borrow().len() < 3 && Instant::now() < deadline {
        server
            .event_loop
            .dispatch(
                deadline.saturating_duration_since(Instant::now()),
                &mut server.state,
            )
            .unwrap();
    }
    let attempts = attempts.borrow();
    assert_eq!(attempts.len(), 3, "listener did not retry");
    for pair in attempts.windows(2) {
        let delay = pair[1].0.duration_since(pair[0].0);
        assert!(
            delay >= Duration::from_millis(100),
            "listener retried after {delay:?}, before the accept backoff expired"
        );
    }
    assert!(attempts[2].1, "pending connection was not accepted");
}

#[test]
fn accept_warnings_are_rate_limited() {
    let mut warnings = AcceptWarnings::default();
    let start = Instant::now();
    assert!(warnings.should_log(start));
    assert!(!warnings.should_log(start));
    assert!(!warnings.should_log(start + AcceptWarnings::INTERVAL / 2));
    assert!(warnings.should_log(start + AcceptWarnings::INTERVAL));
    assert!(!warnings.should_log(start + AcceptWarnings::INTERVAL));
}
