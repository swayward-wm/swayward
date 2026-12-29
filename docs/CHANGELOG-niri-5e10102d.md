# Niri Rebase Changelog (`9e72e491` → `5e10102d`)

This changelog summarizes the upstream niri features, protocol additions, backend/rendering fixes, and configuration options gained by rebasing swayward from its `26.10` base (`9e72e491`, 93 commits after `v26.04`) onto upstream niri `5e10102d` (385 commits after `v26.04`, +292 upstream commits, Smithay `0c05927e` → `ac5991ed`).

---

## Wayland Protocols & Screen Capture

- **`ext-image-copy-capture-v1` (outputs, toplevel windows, and cursors):** Full protocol support for modern screen, window, and cursor capture (`wayvnc`, `wl-mirror`, `xdg-desktop-portal-wlr`, OBS), gated by `client_is_unrestricted`, with DMABUF/SHM buffer negotiation, damage tracking, cursor hotspot/position sessions, dead-session cleanup, and `is-window-cast-target` window rule matching.
- **`xx-hotkey-v1` protocol:** Client-requested global hotkey registration (including per-keycode press/release delivery, modifier-only tap binds, compositor-bind shadowing checks on registration and config reload, and `xdg-activation` token minting).
- **GlobalShortcuts portal (`org.gnome.Shell` accelerator interface):** Support for XDG GlobalShortcuts portal accelerator grabbing/activation/deactivation, routed via `org.freedesktop.impl.portal.GlobalShortcuts=gnome;` in `resources/swayward-portals.conf`.
- **`-restricted` Wayland socket:** Automatically creates `<wayland-socket>-restricted` alongside the primary Wayland socket for binding into sandboxes without exposing privileged protocols.
- **PipeWire screencast improvements:**
  - SHM buffer fallback negotiation (making GBM optional for PipeWire casts).
  - `PipeWireStreamAddedV2` support and preserved screencast frame cadence.
  - Retained SHM mappings for buffer lifetime and `debug { disable-pipewire-dmabuf; }` option.
- **DRM leasing (`drm-lease`):** Output config option `drm-lease` (e.g. for VR headsets) with automatic connector revocation on disconnect.
- **Smithay virtual keyboard & virtual pointer:** Migrated to Smithay's built-in `virtual_keyboard` and `virtual_pointer` implementations, adding automatic configured-keymap restore and `fcitx5`/`wtype` compatibility fixes.
- **XDG decoration v2 (`xdg-deco v2`):** Updated decoration lifecycle handling for Smithay's v2 decoration state.

---

## Backend, Rendering & Session

- **Invisible windows:** `xdg_toplevel` suspended state after three seconds out of sight, and full-rate frame callbacks for invisible windows that are being cast.
- **Input method on the lock screen:** The input method's layer surfaces (an on-screen keyboard) and popups show on the lock screen. Its popups can extend past the window and ignore the window opacity.
- **Smithay upgrade (`ac5991ed`) & MSRV 1.88:** Direct scanout for solid-color elements (`UnderlyingStorage`), updated `rust-version = "1.88"` and `.#msrv` dev shell, and upstream Smithay fixes.
- **`libdisplay-info` 0.4 support:** Updated EDID parsing and Nix flake inputs for `libdisplay-info` 0.4.
- **TTY & VBlank robustness:**
  - CTM fallback for approximate gamma when legacy gamma LUT is unavailable.
  - Avoid redraws when the TTY is inactive.
  - Reset buffer ages on failed frame queue and drop `vblank_frame` on more render errors.
  - Don't fail session lock when a transient redraw cannot complete.
- **Winit nested backend:**
  - Default output scale to host window scale.
  - Hide host cursor by default (`debug { nested-show-host-cursor; }` to show it).
  - Release held keys on lost focus; simulate powering off monitors; clear with black instead of transparent; GBM device support for screencasting.
- **Spawnserver (`async-process`):** Replaces double-forking with a dedicated `swayward-spawnserver` helper for faster, cleaner process spawning (with transient systemd scope support and `CLOEXEC` on `NOTIFY_FD`), and drops the `app-` prefix from systemd transient scope names.
- **D-Bus:** Reacquire replaced D-Bus interface names.

---

## Window Rules, Config & Input

- **`block-out-from ... kind="hide"`:** Hide blocked windows and layers from screen capture (including tiles, titlebars, uncovered top borders, per-window casts, and window screenshots) instead of replacing them with a solid rectangle; block-out mode also blanks sensitive titlebar text/marks.
- **`variable-refresh-rate "fullscreen-only"` (`VrrRule`):** Window rule now supports `on`, `off`, and `fullscreen-only` (activating on-demand VRR when the fullscreen tiled window is above the top layer).
- **Multiple `open-on-output` fallbacks** in `window-rule` and on named workspaces (which also keep `sway-output-assignment` for sway's ordered fallbacks).
- **`custom-shader path="..."`:** Load window open, close, and resize shaders from a file, which is watched for changes.
- **`pinch-sensitivity`:** Scale pinch gestures sent to applications, in `input { touchpad { ... } }` and per window in `window-rule`.
- **`focus-follows-mouse outputs-only=true`:** Focus outputs, but not windows, under the pointer. Sway's `focus_follows_mouse yes|always` commands turn it off.
- **`toggle-touchpad` action:** Turn touchpads off and on at runtime.
- **`change-vt` action:** Can now be bound in the config.
- **`focus-window-previous scope="..." filter="..."`:** Limit the action to the output, the workspace, or the same application.
- **Size override rules on maximized & fullscreen windows:** `min-width`, `max-width`, `min-height`, and `max-height` window rules now apply to maximized and fullscreen windows.
- **`fullscreen-backdrop-color`:** Configurable backdrop color behind fullscreen windows in `layout { ... }` (default black).
- **`offscreen-fps` window rule:** Keep an invisible window drawing at a configured FPS. Without it, invisible windows no longer get frame callbacks once a second. niri's `force-send-frame-callbacks` IPC action is a bind action here.
- **`grab-mouse-when-focused` window rule:** Confine pointer motion to the focused window's visual bounds.
- **Power-key wake suppression (`PrepareForSleep`):** Ignores power-key presses while asleep and for 3 seconds after resume so waking the system does not immediately re-suspend it.
- **Keyboard & keybinds:**
  - Compositor-side key repeat for clients that support it.
  - Live reload of the `xkb { file }` keymap.
  - Bare modifier triggers (`Mod`, `Alt`, `Super`, `Ctrl`, `Shift`, `Mod3`, `Mod5`) for keybinds, `xx-hotkey-v1`, and `GlobalShortcuts`, with implied-modifier formatting in the hotkey overlay.
  - `XF86`-prefixed key name fallback in `Key::from_str` (required by `xdg-desktop-portal-gnome` GlobalShortcuts) and NUL-byte rejection.
  - Update physical keyboard LEDs and preserve virtual-keyboard/configured keymap state across config reloads.
  - Drain and fire pending `--release` binds on VT switch, suspend, and nested focus loss; allow sway `exec`/`exec_always` binds during screenshot UI.
- **Pointer & touch:**
  - Don't warp the cursor to an output it is already on.
  - Signal scroll-stop events for continuous scroll sources (`AxisSource::Continuous`).
  - Accept `xdg-activation` tokens from touch input and cancel pointing grabs when locking the screen.
  - Unadjusted clock for MRU `baba-is-float` animation.

---

## Not Adopted / Deferred

- **Not applicable (niri-only subsystems):**
  - Scrolling layout gestures, column-sizing tweaks, `tile_pos_in_workspace_view`, and `move-column-to-new-workspace-*` actions (swayward uses an i3/sway container tree).
  - Niri's JSON IPC client additions (`niri msg --print-request`, `raw-request`, `Event::TouchpadToggled`) — swayward exposes sway IPC (`swaywardmsg`).
  - Niri's `BoundAction` (`press`/`release` KDL blocks) — swayward keeps sway's `Bind` model (`action` + `release` flag, `input_device`, `group`, `mouse_regions`).
  - Upstream's `rs.bxt.niri.desktop` desktop entry (not shipped in swayward's packaging).
- **Deferred (tracked in `docs/data/divergence/niri-rebase-5e10102d.toml`):**
  - Separate horizontal/vertical scroll binding tracking.
