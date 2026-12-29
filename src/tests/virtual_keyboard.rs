//! `zwp_virtual_keyboard_v1` next to a physical keyboard.

use std::io::Write as _;
use std::os::fd::AsFd as _;
use std::time::{Duration, Instant};

use smithay::input::keyboard::xkb;
use smithay::reexports::rustix::fs::{memfd_create, MemfdFlags};
use smithay::reexports::wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1;
use swayward_config::input::XkbFile;
use swayward_config::Config;
use wayland_client::protocol::wl_keyboard::{KeyState, KeymapFormat};

use super::client::ClientId;
use super::ipc::{active_workspace_name, key_event};
use super::Fixture;

const SUPER: u32 = 133;
/// The key labelled X on a US keyboard. It is Q on Dvorak.
const X: u32 = 53;

const BINDS: &str = r#"
binds {
    Mod+x { command "rename workspace to bound-x"; }
    Mod+q { command "rename workspace to bound-q"; }
}
"#;

fn fixture() -> (Fixture, ClientId) {
    let mut f = Fixture::with_config(Config::parse_mem(BINDS).unwrap());
    f.add_output(1, (1280, 720));
    let client = f.add_client();
    (f, client)
}

fn virtual_keyboard(
    f: &mut Fixture,
    client: ClientId,
    format: KeymapFormat,
    keymap: &str,
) -> ZwpVirtualKeyboardV1 {
    let fd = memfd_create("swayward-test-keymap", MemfdFlags::CLOEXEC).unwrap();
    let mut file = std::fs::File::from(fd);
    file.write_all(keymap.as_bytes()).unwrap();
    file.write_all(&[0]).unwrap();

    let state = &f.client(client).state;
    let manager = state.virtual_keyboard_manager.as_ref().unwrap();
    let keyboard = manager.create_virtual_keyboard(state.seat.as_ref().unwrap(), &state.qh, ());
    keyboard.keymap(format as u32, file.as_fd(), keymap.len() as u32 + 1);
    f.roundtrip(client);
    keyboard
}

fn dvorak() -> String {
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    xkb::Keymap::new_from_names(
        &context,
        "",
        "",
        "us",
        "dvorak",
        None,
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    )
    .unwrap()
    .get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1)
}

fn tap(f: &mut Fixture, client: ClientId, keyboard: &ZwpVirtualKeyboardV1, key: u32) {
    keyboard.key(1, key - 8, KeyState::Pressed as u32);
    keyboard.key(2, key - 8, KeyState::Released as u32);
    f.roundtrip(client);
}

/// The virtual keyboard stays around after typing, as those of input methods do.
#[test]
fn physical_keys_use_the_configured_keymap_after_a_virtual_keyboard_typed() {
    let (mut f, client) = fixture();
    let keyboard = virtual_keyboard(&mut f, client, KeymapFormat::XkbV1, &dvorak());

    for _ in 0..2 {
        keyboard.key(1, SUPER - 8, KeyState::Pressed as u32);
        tap(&mut f, client, &keyboard, X);
        keyboard.key(3, SUPER - 8, KeyState::Released as u32);
        f.roundtrip(client);
        assert_eq!(active_workspace_name(&mut f).as_deref(), Some("bound-q"));
        assert!(f.swayward().virtual_keyboard_keymap.is_some());

        key_event(&mut f, SUPER, true);
        assert!(f.swayward().virtual_keyboard_keymap.is_none());
        key_event(&mut f, X, true);
        key_event(&mut f, X, false);
        key_event(&mut f, SUPER, false);
        assert_eq!(active_workspace_name(&mut f).as_deref(), Some("bound-x"));
    }
}

#[test]
fn a_virtual_keyboard_does_not_release_a_physically_held_key() {
    let (mut f, client) = fixture();
    let keyboard = virtual_keyboard(&mut f, client, KeymapFormat::NoKeymap, "");

    key_event(&mut f, SUPER, true);
    tap(&mut f, client, &keyboard, SUPER);
    assert!(f.niri_state().modifier_state().logo);
    key_event(&mut f, X, true);
    assert_eq!(active_workspace_name(&mut f).as_deref(), Some("bound-x"));

    key_event(&mut f, X, false);
    key_event(&mut f, SUPER, false);
    assert!(!f.niri_state().modifier_state().logo);
}

fn reload_with_keymap(f: &mut Fixture, file: Option<XkbFile>) {
    let mut config = Config::parse_mem(BINDS).unwrap();
    config.input.keyboard.xkb.file = file;
    f.niri_state().reload_config(Ok(config));
}

fn press_mod_x(f: &mut Fixture) {
    key_event(f, SUPER, true);
    key_event(f, X, true);
    key_event(f, X, false);
    key_event(f, SUPER, false);
}

#[test]
fn changed_xkb_file_is_applied_on_reload() {
    let (mut f, _) = fixture();

    reload_with_keymap(&mut f, Some(XkbFile(Some(dvorak()))));
    press_mod_x(&mut f);
    assert_eq!(active_workspace_name(&mut f).as_deref(), Some("bound-q"));

    // An unreadable file falls back to the rest of the xkb config.
    reload_with_keymap(&mut f, Some(XkbFile(None)));
    press_mod_x(&mut f);
    assert_eq!(active_workspace_name(&mut f).as_deref(), Some("bound-x"));
}

fn key_events(f: &mut Fixture, client: ClientId) -> usize {
    f.double_roundtrip(client);
    f.client(client).state.keyboard_key_events.len()
}

fn wait_for_key_events(f: &mut Fixture, client: ClientId, count: usize) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while key_events(f, client) < count {
        assert!(Instant::now() < deadline, "timed out waiting for repeats");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn assert_no_more_key_events(f: &mut Fixture, client: ClientId) {
    let before = key_events(f, client);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(key_events(f, client), before);
}

#[test]
fn compositor_repeats_a_held_key_for_the_client() {
    let config = r#"
        input { keyboard { repeat-delay 20; repeat-rate 100; }; }
        binds { Mod+x repeat=false { command "rename workspace to bound-x"; }; }
    "#;
    let mut f = Fixture::with_config(Config::parse_mem(config).unwrap());
    f.add_output(1, (1280, 720));
    let client = f.add_client();
    let window = f.client(client).create_window();
    let surface = window.surface.clone();
    window.commit();
    f.roundtrip(client);
    let window = f.client(client).window(&surface);
    window.attach_new_buffer();
    window.set_size(400, 300);
    window.ack_last_and_commit();
    f.double_roundtrip(client);

    key_event(&mut f, X, true);
    wait_for_key_events(&mut f, client, 4);
    let repeated = &f.client(client).state.keyboard_key_events;
    assert!(repeated.iter().all(|key| *key == X - 8), "{repeated:?}");
    key_event(&mut f, X, false);
    assert_no_more_key_events(&mut f, client);

    // A key consumed by a bind doesn't reach the client, and neither do its repeats.
    key_event(&mut f, SUPER, true);
    key_event(&mut f, X, true);
    assert_no_more_key_events(&mut f, client);
    key_event(&mut f, X, false);
    key_event(&mut f, SUPER, false);

    // Turning off key repeat stops the ongoing one.
    let before = key_events(&mut f, client);
    key_event(&mut f, X, true);
    wait_for_key_events(&mut f, client, before + 3);
    let config = config.replace("repeat-rate 100", "repeat-rate 0");
    f.niri_state()
        .reload_config(Ok(Config::parse_mem(&config).unwrap()));
    assert_no_more_key_events(&mut f, client);
}
