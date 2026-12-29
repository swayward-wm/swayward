# beta4 release notes

Beta4 is the fourth beta on the 26.10 line, based on niri commit `9e72e491`
(93 commits after `v26.04`). It brings `swaywardmsg` CLI parity with
`swaymsg 1.12`, an optional Nix `swayward-swaymsg-shim` package, fixes a
tiled border-resize animation glitch, and lands 26 audit fixes across IPC
escaping, scratchpad/criteria commands, layout resizing, tests, and docs.

## Changes you may notice on the desktop

- **Tiled border resize stays still instead of springing (#57, #58).**
  Dragging a split border or running `resize` on tiled containers no longer
  triggers mismatched geometry animations on adjacent windows.
- **`focus parent` highlights every descendant view.** Focusing a container
  now applies focused border styling to every visible view below it, matching
  sway's `parent_focused` behaviour.
- **Scratchpad & criteria command fixes (#68).** `[con_mark=...] kill` on a
  hidden scratchpad split now closes every child window in the group;
  comma-chained criteria commands preserve container identity across
  cross-workspace moves (`[con_mark=grp] move container to workspace two, kill`);
  and `scratchpad show` moving an already-shown group to another workspace
  disables destination fullscreen.
- **Output wildcard, floating resize & numeric workspace gaps (#67).**
  `output * enable` now reaches disabled outputs; `floating enable, resize set`
  in the same command batch uses live floating state (pixels rather than
  percentage); nested splits inside floating groups can be resized directly;
  and runtime `workspace <N> gaps ...` applies when plain-numeric workspace
  `<N>` is created.

## CLI, IPC & packaging

- **`swaywardmsg` option parity with `swaymsg 1.12` (#59, #60).**
  `swaywardmsg` now accepts attached short-option values (`-tget_tree`),
  clustered flags (`-rtget_tree`, `-rp`), `--type=...`, and
  `--socket=...`, verified against 24 golden tests captured from `swaymsg 1.12`.
- **Optional `swayward-swaymsg-shim` Nix package (#59, #60).** The flake now
  exports an optional `swayward-swaymsg-shim` package providing a `swaymsg`
  symlink to `swaywardmsg`, while keeping the main `swayward` package
  collision-free with `sway`.
- **IPC JSON escaping & subscribe parity (#65).** `Event::Tick` payloads
  (with C-string NUL truncation) and non-UTF-8 `RUN_COMMAND` error replies
  now escape quotes, backslashes, and control bytes like `json-c` while
  preserving raw bytes `>= 0x80`; initial tick spacing matches sway's
  literal; and `IPC_SUBSCRIBE` retains valid event masks before a rejected
  entry.
- **`sway-to-kdl` warns on `swaynag` bindings (#53).**
- **Nix CI & dev shell.** CI runs from the flake, and `./contrib/fast-gate`
  works directly inside `nix develop` (#66).

## Documentation & tests

- Documented windowed fullscreen as an additive niri feature (#63).
- Corrected drifted sway source citations and wiki/migration docs (#64).
- Closed false-pass gaps in `i3_conformance`, `GET_TREE` property checks,
  CI's targeted-oracle test ordering, and `swaywardmsg` test deadlines (#66).

## Credits

Thanks to Mark Stosberg for the reports and pull requests behind #53, #57–#60,
and #63: `swaynag` translator warnings, tiled border resize, `swaywardmsg`
option parsing and Nix shim packaging, and windowed-fullscreen docs.

## Oracle

No new black-box T4 oracle snapshot was regenerated for beta4; the published
compatibility counts remain the `swayward-v26.10.0-beta.3` (`fc39ac88`)
measurement in
[sway-ipc-oracle](https://github.com/swayward-wm/sway-ipc-oracle) at
[`92945a6e`](https://github.com/swayward-wm/sway-ipc-oracle/tree/92945a6ea5137be392f0db677b45b822c9bb505b),
pinned by [`tests/oracle.toml`](../tests/oracle.toml). See
[beta3 release notes](RELEASE-NOTES-beta3.md#oracle) for the full tables.
