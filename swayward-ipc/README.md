# swayward-ipc

Types and blocking clients for interfacing with the swayward Wayland compositor.

Use `sway_socket::SwaySocket` for sway-compatible IPC over `$SWAYSOCK`. `MessageType` selects the
request, `send` returns its raw JSON reply, and `read_event` reads events after a subscribe request.
The `legacy` and `socket` modules hold types and a client inherited from niri's line-delimited JSON
protocol. The compositor does not serve that protocol; clients should not use these modules.

```rust,no_run
use swayward_ipc::{sway_socket::SwaySocket, MessageType};

let mut socket = SwaySocket::connect()?;
let tree = socket.send(MessageType::GetTree, "")?;
println!("{tree}");
# Ok::<(), swayward_ipc::sway_socket::SwayError>(())
```

## Backwards compatibility

This crate follows the swayward version.
It is **not** API-stable in terms of the Rust semver.
In particular, expect new struct fields and enum variants to be added in patch version bumps.

It is not published to crates.io. Depend on a release tag, which also keeps breaking changes out:

```toml
[dependencies]
swayward-ipc = { git = "https://github.com/swayward-wm/swayward", tag = "swayward-v26.12.2" }
```
