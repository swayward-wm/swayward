Swayward keeps sway's nested-tree behavior and IPC contract where possible, but
it is not a drop-in replacement for every sway subsystem.

Check these differences before moving a session:

- **Configuration uses KDL.** Run `swayward-sway-to-kdl` and review every
  manual-attention item. See [Migrate a sway config](https://github.com/swayward-wm/swayward/wiki/SWAY_CONFIG_MIGRATION).
- **No managed bar.** Swayward has no `bar {}` block and does not launch
  swaybar. Configure Waybar or another layer-shell bar directly.
- **X11 identity is limited.** `xwayland-satellite` presents X11 applications as
  Wayland toplevels, so separate X11 class, instance, role, and XID data do not
  reach swayward.
- **Some runtime commands are missing.** Unsupported commands fail explicitly.
  See [Sway compatibility](Sway-Compatibility.md) for the practical boundary.
- **Some i3 structures are absent because sway omits them too.** Examples
  include floating wrapper nodes, output `content` nodes, JSON layout restore,
  and the i3 `open` command.
- **No `swaymsg` binary.** Swayward ships `swaywardmsg` (compatible with
  `swaymsg`) rather than `swaymsg` itself so the package does not collide with
  `sway`. Scripts expecting `swaymsg` can symlink `swaywardmsg` or install the
  optional `swayward-swaymsg-shim` Nix package (see
  [README](https://github.com/swayward-wm/swayward/blob/main/README.md#using-it)).
- **No `swaynag`.** `swaynag` is not shipped. For exit confirmation, the most
  common swaynag binding in sway configs, use swayward's built-in `quit` action
  (`{ quit; }`), which asks for confirmation itself; `swayward-sway-to-kdl`
  flags swaynag bindings with this suggestion. Third-party swaynag replacements
  exist, but none is tested or supported here.
- **Desktop integration differs.** Swayward defaults to the GNOME portal
  backend for its window picker and dynamic cast target.

The [source-cited decision ledger](https://github.com/swayward-wm/swayward/blob/main/docs/KNOWN_DEVIATIONS.md)
covers exact command behavior, workspace rules, Xwayland boundaries, and the
reasons behind each deliberate difference.

## Features Inherited from Niri

These are additive features that Swayward keeps from niri. No sway client can
observe them, and sway has no equivalent.

* [Animations](./Configuration:-Animations.md)
* [Window effects](Window-Effects.md)
* [Gesture configuration](./Configuration:-Gestures.md)
* [Recent windows](./Configuration:-Recent-Windows.md)
* [Windowed fullscreen](Fullscreen-and-Maximize.md#windowed-fullscreen)
