# beta5 release notes

Beta5 is the fifth beta on the 26.10 line, based on niri commit `9e72e491`
(93 commits after `v26.04`). It eliminates tiled border-resize jitter and
collapsing, preserves output-management overrides across unplug/replug,
improves nested config testing in `sway-to-kdl`, implements
`ipc_kill_timeout`, and fixes two sway/i3 conformance issues around
scratchpad floating splits and multi-match `move workspace to output`.

## Changes you may notice on the desktop

- **Tiled resize borders move in lockstep (#69).** Tiled border drags and
  `resize` commands now send new window sizes in one transaction and hold
  the previous layout on screen until visible clients commit (with a
  wall-clock 300 ms limit for unresponsive clients; hidden tabbed/stacked
  windows do not hold or throttle the visible border).
- **Minimum tiled window size enforced during drags (#73).** Dragging a
  tiled border now stops at sway's 100×60 minimum on each axis instead of
  allowing a window to collapse until it disappears, while keeping the
  drag live at the limit.
- **Output-management preserves absent output configs (#74).** Applying a
  `wlr-output-management` profile (such as kanshi) that omits a temporarily
  disconnected output now merges into the runtime output config instead of
  replacing it, preserving per-output layout overrides when the output
  reconnects.
- **Floating split height after `scratchpad show` (#35).** `Mapped::set_untiled`
  now clears tiled edges before sending the floating configure, sending a
  single configure with both size and edge state so cell-snapping terminals
  like `foot` no longer split at a stale tiled height.
- **Multi-match `move workspace to output` focus & sticky floaters (#36).**
  Criteria-driven `move workspace to output` now focuses each moved
  workspace (so the last match keeps focus, matching sway), ranks empty
  workspaces in `GET_TREE` root `focus`, and carries sticky floaters only
  from a more recently focused workspace.

## CLI, IPC & config translation

- **`sway-to-kdl`: `Mod4` and `Super` map to `Mod` (#70).** Translated
  keybindings now use `Mod` (Super normally, Alt when nested) so a
  translated Sway config can be tested in a nested session. Runtime
  `swaymsg bindsym`/`unbindsym Mod4+...` now resolves `Mod` through the
  active mod key so it matches translated `Mod+...` bindings.
- **`ipc-kill-timeout-ms` / `ipc_kill_timeout` (#37).** Added an opt-in
  `ipc-kill-timeout-ms` KDL setting (and `sway-to-kdl` translation for
  `ipc_kill_timeout`) to drop IPC clients whose socket stops accepting
  bytes past the timeout, bringing i3 `298-ipc-misbehaving-connection.t`
  to pass.

## Credits

Thanks to Mark Stosberg for the reports and pull request behind #69, #70,
#73, and #74: tiled resize border jitter, `sway-to-kdl` `Mod` mapping,
minimum tiled resize dimensions, and output-management config preservation.

## Oracle

No new black-box T4 oracle snapshot was regenerated for beta5; the published
compatibility counts remain the `swayward-v26.10.0-beta.3` (`fc39ac88`)
measurement in
[sway-ipc-oracle](https://github.com/swayward-wm/sway-ipc-oracle) at
[`92945a6e`](https://github.com/swayward-wm/sway-ipc-oracle/tree/92945a6ea5137be392f0db677b45b822c9bb505b),
pinned by [`tests/oracle.toml`](../tests/oracle.toml). See
[beta3 release notes](RELEASE-NOTES-beta3.md#oracle) for the full tables.
