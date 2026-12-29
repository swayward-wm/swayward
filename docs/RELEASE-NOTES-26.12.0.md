# 26.12.0 release notes

26.12.0 is the first stable swayward release. It is based on niri `v26.12`
(`916ab0ab`) and starts the 26.12 line; the betas were on the 26.10 line, based
on a niri commit after `v26.04`. It brings niri 26.12's features to swayward's
container tree, and fixes crashes, lost windows and differences from sway found
since beta5.

## Before you upgrade

- **Quitting from the lock screen** now needs `allow-when-locked=true` on the
  `quit` bind.
- **Invisible windows no longer draw once a second.** Use the `offscreen-fps`
  window rule for a window that must keep drawing.
- **A relative `xkb { file }` path** is now relative to the config file.
- **A failed `sway-to-kdl` read** now exits 1 and writes nothing, instead of
  writing a default config.
- **Building from source needs Rust 1.88.**

## New from niri 26.12

- **Screen capture.** `ext-image-copy-capture-v1` captures outputs, windows and
  cursors. Portal screenshots cover every output and are correct at fractional
  scales. PipeWire casts work without GBM.
  `block-out-from ... kind="hide"` hides a window from captures instead of
  drawing a rectangle over it.
- **Global shortcuts.** Applications can register hotkeys through the
  GlobalShortcuts portal or `xx-hotkey-v1`. See
  [Global shortcuts](https://github.com/swayward-wm/swayward/wiki/Global-Shortcuts).
- **Input.** `toggle-touchpad`, `focus-panel-next`, `focus-panel-previous` and
  bindable `change-vt` actions; `pinch-sensitivity`;
  `focus-follows-mouse outputs-only=true`; bare modifiers as binds;
  compositor-side key repeat; and live reload of the `xkb` keymap file.
- **Window rules.** `grab-mouse-when-focused`, `offscreen-fps`,
  `variable-refresh-rate "fullscreen-only"`, and several `open-on-output` lines
  as fallbacks, which named workspaces accept too.
- **Appearance.** `custom-shader path="..."` loads animation shaders from a
  file and reloads them when it changes. `fullscreen-backdrop-color` sets the
  color behind fullscreen windows.
- **Outputs and lock screen.** DRM leasing for VR headsets, libdisplay-info 0.4
  support, and on-screen keyboards on the lock screen.
- **Sandboxes.** A second Wayland socket, `<socket>-restricted`, leaves out the
  privileged protocols.

The [niri rebase changelog](CHANGELOG-niri-5e10102d.md) has the longer list and
what was not adopted.

## Fixes

### Stability

- A failing `accept` on the IPC socket no longer ends the session.
- A popup of a hidden scratchpad window, and a drop beside a root-level window
  under `workspace_layout tabbed` or `stacking`, no longer panic.
- Dropping a dragged window on another one no longer loses that window when the
  drag's source workspace is gone.
- Extreme coordinates sent by a client no longer overflow.

### Session lock and input

- Gestures, release binds and `gap-resize` can no longer act behind the lock
  screen or the screenshot UI.
- A session lock is not confirmed while the TTY is inactive, and a locker that
  died early can be replaced.
- A physical keyboard gets its keymap back after a virtual keyboard changed it.
- Scroll and stylus binds work with Num Lock or Caps Lock on.

### Layout and scratchpad

- Tiled windows have square corners when there are no gaps around them (#75).
- Tab and stack strips outside a fullscreen container are neither drawn nor
  clickable, and a fullscreen split has no inner gaps.
- `scratchpad show` with criteria fetches a group from another workspace.
  Without criteria it first focuses a visible scratchpad window, as sway does.
- `fullscreen` and `layout` with criteria work on floating windows and groups.

### Commands, IPC and tools

- `for_window` commands after `;` act on the matched window, not the focused
  one. Quotes inside an argument are kept, as in sway.
- A window's `focus` or `urgent` event is no longer lost when its title changes
  at the same time, and workspace events list the right sticky windows.
- `GET_OUTPUTS` lists every mode of an active output.
- `swaywardmsg` exits quietly when its output is closed, for example by `head`.
- `sway-to-kdl` translates `for_window ... layout`, quoted colors and fonts, and
  `mode --custom`, and reports input values swayward does not support instead of
  writing a config that fails to load.

## Packages

Besides the files attached to the release, packages are published to an APT
repository (Ubuntu 24.04), a Pacman repository (Arch) and Fedora Copr. See
[Installing swayward](INSTALL.md).

## Credits

Thanks to Mark Stosberg for the square-corner work in #75, and to niri's
contributors for the 26.12 release this is built on.

## Oracle

Compatibility counts were measured on `swayward-v26.12.0` (`7969db65`) in
[sway-ipc-oracle](https://github.com/swayward-wm/sway-ipc-oracle) at
[`a5214391`](https://github.com/swayward-wm/sway-ipc-oracle/tree/a5214391565f55b760dcf867c209b2f09d4ca063),
pinned by [`tests/oracle.toml`](../tests/oracle.toml). See
[`docs/I3_SUITE_RESULTS.md`](I3_SUITE_RESULTS.md) and the oracle's
[results page](https://github.com/swayward-wm/sway-ipc-oracle/blob/a5214391565f55b760dcf867c209b2f09d4ca063/docs/results.md)
for the full tables:

| Sway-compatibility corpus (reference: sway 1.12) | Match | Mismatch | Unstable |
|---|---:|---:|---:|
| Hand-picked state scenarios | 4,970 | 17 | 0 |
| Event streams | 44 | 1 | 0 |
| States reached by i3's test sequences | 4,157 | 3 | 0 |
| Random 20-step sequences | 467 | 33 | 0 |
| Malformed commands | 195 | 0 | 0 |
| Broken IPC framing | 6 | 4 | 0 |

In the upstream i3 test suite (stable filter over 3,755 assertions):
1,464 pass / 12 skip / 786 fail / 1,469 unreached / 0 unstable / 24 flaky.
Relative to `swayward-v26.10.0-beta.3` (`fc39ac88`), i3-derived states gained
6 matches (3 remaining, all harness issues) and random sequences moved from
466 match / 1 unstable to 467 match / 0 unstable; `scratchpad_shown` in events
(1 mismatch) and 6 assertions in `167-workspace_layout.t` regressed and are
classified in the oracle. The fixes above are covered by headless tests; those
that need a GPU, a real touchpad or a TTY switch were not tested on hardware.
