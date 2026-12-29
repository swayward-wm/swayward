The translator converts a sway or SwayFX configuration to swayward KDL. It keeps
every unsupported active directive as a source-located comment and also reports
it on standard error.

## Translate and validate the config

```sh
swayward-sway-to-kdl ~/.config/sway/config >~/.config/swayward/config.kdl
swayward validate -c ~/.config/swayward/config.kdl
```

`swayward validate` also parses the sway command in every bind and
`sway-for-window-command`, and warns about one that sway would refuse whatever
is focused.
Sway reads a binding's command only when the key is pressed, so this can report
a typo that sway has been loading without complaint. A command sway accepts
that swayward has not implemented is reported as "not implemented in swayward"
rather than as invalid: the config is not wrong, but that command will do
nothing here. A command whose arguments use a `$variable` is not checked.

These are warnings, and the config still validates, because the same config
loads in sway. Pass `--strict` to make `swayward validate` fail on them:

```sh
swayward validate --strict -c ~/.config/swayward/config.kdl
```

`swayward-sway-to-kdl` installs with swayward and needs Python. From a source
checkout it is `contrib/sway-to-kdl`. Cargo is not required either way.

Do not discard the translator's standard error. For example:

```text
manual attention: 3 directive(s)
  /home/user/.config/sway/config:24: unhandled output directive: bg /path/to/wallpaper fill
```

If the config itself cannot be read, the translator prints the reason, writes no
KDL and exits with status 1.

The generated file contains the same item as a `// sway-to-kdl:` comment. Search
for every such comment before using the configuration:

```sh
rg 'sway-to-kdl:' config.kdl
```

Top-level sway `exec` becomes `spawn-sh-at-startup`, which preserves its
startup-only behavior and shell syntax. `exec_always` also keeps its startup
effect, but emits manual attention because sway runs it again on reload while
swayward has no reload-time startup hook.

The repository tests translate pinned copies of the sway and SwayFX default
configs. The sway copy was taken during the 1.12 development cycle and is
byte-identical to the `config.in` in sway 1.12, the release swayward targets,
so it keeps its `sway-1.11-default.conf` file name. The tests check that
reported directives remain in the output, and parse the resulting KDL. They also pin the counts, because this document quotes them: the
sway default produces four manual-attention items and the SwayFX default
six. A rise fails the suite. Directives that explicitly request behavior already
provided by swayward's defaults remain visible as `// sway-to-kdl: satisfied by
swayward defaults` comments, but do not count as manual-attention items. The project
has also translated and validated the upstream sway and SwayFX default files once
by hand. These checks do not prove that the translator covers a personal
configuration.

## Review bindings first

`bindsym` becomes a binding with a quoted sway command:

```sway
bindsym $mod+h focus left
```

```kdl
binds {
    Mod+h { command "focus left"; }
}
```

The sway modifiers `Mod4` and `Super` both become `Mod`. `Mod` is Super in a
normal session and Alt when swayward runs nested in another compositor, so you
can try the translated bindings in a window. In a nested session, a `Mod4`
binding therefore uses the same keys as the `Mod1` or `Alt` binding for that key.
A binding that holds both loses one: `Mod4+Mod1+b` becomes `Mod+Alt+b`, which is
only `Alt+b` when nested. Set `mod-key-nested` to another modifier to keep them
apart.

`swaymsg bindsym` and `swaymsg unbindsym` read `Mod4` as Super, so in a normal
session `Mod4+a` replaces or removes the translated `Mod+a` binding. When nested,
name that binding `Mod+a` instead.

`floating_modifier Mod4` becomes `floating-modifier "Super"`, which stays Super
when nested. Set `mod-key` and `mod-key-nested` in `input {}` to change `Mod`.

`bindcode` becomes a `code:N` binding. Variables are expanded in source order.
The same command parser handles key bindings and `swaymsg` requests, so a
binding's command is kept as sway stores it.

As in sway, a later binding for the same keys replaces the earlier one, and a
comment records the replacement unless the binding has `--no-warn` or repeats
the earlier binding exactly, which leaves no comment. Bindings that swayward
cannot express are reported: one that holds `Mode_switch`, which sway treats
as both group 2 and a key, one with no key, one with more than one key, and
one with `--exclude-titlebar` but neither `--whole-window` nor `--border`,
which sway never runs. Two bindings that sway keeps apart but that translate
to the same KDL binding, such as `BTN_SIDE` and `BTN_BACK`, which are both
`MouseBack`, keep the first and report the second.

Sway binding modes become KDL `mode "name" { ... }` blocks. Bindings can enter
and leave modes with commands such as `mode "resize"` and `mode "default"`.

The translator does not check binding commands against swayward's command
subset. Check the
[Sway compatibility guide](https://github.com/swayward-wm/swayward/wiki/Sway-Compatibility)
before replacing or retaining a command by hand.

## Review unsupported directives

Check these areas after bindings:

### Replace swaybar

Swayward does not ship swaybar or read `bar {}` blocks. Configure Waybar in its
own JSON or JSONC and CSS files, then start it with:

```kdl
spawn-at-startup "waybar"
```

Do not copy `status_command`, `colors`, or other swaybar settings into KDL;
convert them to the corresponding Waybar modules and style. Waybar 0.15.0 has
passed a manual smoke test against swayward, but that test is not automated.

### Convert device-specific inputs

Generic `type:keyboard`, `type:pointer`, `type:touchpad`, `type:tablet_tool`, and
`type:touch` selectors are translated in block and single-line forms. A `*`
selector is translated for global XKB and repeat settings. Swayward cannot
configure an individual device by sway's `vendor:product:name` identifier;
input settings apply to every device of a class. Move settings from an
`input "<identifier>" {}` block to the matching `keyboard`, `mouse`, `touchpad`,
`tablet`, or `touch` KDL section only if applying them to the whole class is
acceptable. Otherwise keep the generated manual-attention comment.

### Gesture and switch bindings

- **Gesture bindings:** `bindgesture` and `unbindgesture` are reported. Swayward
  keeps its additive four-finger overview swipe and forwards pinch and hold
  gestures to clients, but cannot bind swipe, pinch, or hold gestures to sway
  commands. See [Gesture bindings](KNOWN_DEVIATIONS.md#gesture-bindings).
- **Switch bindings:** `bindswitch` and `unbindswitch` are reported. Swayward's
  `switch-events {}` supports only unconditional process spawning. It cannot
  preserve sway command dispatch, binding modes, `toggle`, `--locked`, or
  `--reload` behavior. See [Switch bindings](KNOWN_DEVIATIONS.md#switch-bindings).

## Review partly translated directives

These directives translate in their common forms. Check the generated comments
for the parts that did not:

- **Outputs:** common mode, position, scale, enable, and disable settings are
  translated. Wallpaper and unmatched output settings are reported, as are a
  scale that is not greater than 0 and at most 10, a position outside a
  32-bit integer, and the subcommands `on` and `off`, which sway rejects:
  write `enable` or `disable`. (`disable` becomes the KDL `off` child, and an
  enabled output has no `off`.) So are `output *` settings, as
  swayward has no wildcard output: set them in each output's block. A
  setting given through both a connector name and a make-model-serial
  identifier is reported, as swayward uses only the first
  output block that matches an output.
- **Window rules:** supported `for_window` effects become `window-rule` blocks.
  The `app_id`, `title`, `tiling`, `floating` and `urgent` criteria are
  translated (both `urgent=oldest` and `urgent=latest` map to `is-urgent=true`,
  without sway's urgency-order selection); other criteria, and `for_window`
  commands with no window-rule equivalent, are reported.
- **Seats:** `hide_cursor` and `xcursor_theme` on `seat *` or `seat seat0`
  become the `cursor` block, the later setting winning. Swayward has one seat,
  so other seat names and every other seat directive are reported, as is a
  cursor size outside 1 to 255.
- **Includes:** sway include globs are expanded during translation. Included sway
  directives are translated in place. A pattern that matches no file, or a file
  that cannot be read or whose path cannot be resolved, is reported on its
  include line, and the pattern's other files are still read; a file already
  read is skipped, as sway skips it. Includes that use command substitution, such as Fedora's stock
  `include $(/usr/libexec/sway/layered-include ...)`, are refused; translate the
  drop-in files explicitly or concatenate them into your config first.
- **Titlebars:** configure the font, Pango markup, padding, border thickness,
  and per-state colors in `layout { titlebar { ... } }`. The translator maps
  sway's `font` and `client.*` directives where titlebar fields have equivalent
  semantics. It reports the unmatched indicator and child-border colors; see
  [Client titlebar colors](KNOWN_DEVIATIONS.md#client-titlebar-colors). The
  inherited `tab-indicator` remains a separate configurable accent. Sway itself
  accepts but ignores the legacy `client.background` and `client.placeholder`
  directives; the translator retains each line as a manual-attention comment
  with that distinction and source citation.

## Real-world corpus check

This section is a dated snapshot of a one-time audit; the figures are not
regenerated. A September 2026 audit translated 30 public personal and distribution sway
configs, including Waybar setups, old i3-derived configs, multi-output configs,
large `for_window` rule sets, modular includes, and SwayFX effects. After fixing
two KDL scalar-format bugs found by the audit, all 30 translations validated,
started in a capped nested swayward session, reloaded successfully through
`swaymsg`, and remained responsive. Every one of the 787 unsupported active
source directives appeared in both standard error and the generated KDL; none
was silently dropped.

The initial pass found 308 unsupported top-level or block-syntax items, 156
binding modifiers, 63 `for_window` commands, 59 `exec_always` directives, 55
X11-only `class` criteria, 37 device-specific input selectors, and 23 bars. A
translator follow-up reduced the total from 787 to 393. Grouped `set`, binding,
`exec`, and `for_window` blocks now translate, as do case-insensitive modifier
names, `Mod5`, `nofocus`, opacity, fixed-size, and shortcut-inhibitor window
rules. The remaining common categories are deliberate compatibility limits:
`exec_always` keeps its startup effect but cannot run again on reload;
device-specific input policy cannot be narrowed below a device class; swaybar
configuration belongs in Waybar; and X11 `class` is unavailable through
xwayland-satellite. [X11 window identity](KNOWN_DEVIATIONS.md#x11-window-identity)
describes the last limit. Preserve or replace these items by hand rather than
removing their comments. A pinned 12-entry corpus can be re-run with
`contrib/sway-to-kdl-corpus`, whose sources and hashes are listed in
`contrib/sway-to-kdl-corpus.json`;
the larger one-time sample was kept outside the repository because many source
repositories declare no reusable license.

Read [Differences from sway](https://github.com/swayward-wm/swayward/wiki/Differences-from-Sway)
before switching sessions.

## Review SwayFX effects

SwayFX stores effects as flat directives. Swayward uses nested KDL blocks with
additional controls.

| SwayFX | swayward KDL |
|---|---|
| `blur` | Global `blur {}` plus `window-rule { background-effect {} }` |
| `corner_radius` | `window-rule { geometry-corner-radius; clip-to-geometry; }` |
| `shadows` | `layout { shadow {} }` |
| `dim_inactive` or `default_dim_inactive` | An unfocused `window-rule` with equivalent opacity |
| `layer_effects` | A namespace-matched `layer-rule` with nested effect settings |

Generated comments identify each mapping. Swayward keeps its defaults for
controls that SwayFX does not expose, including gradient interpolation and
animation curves. Review the generated blocks if you need the same appearance.

## Understand the compatibility boundary

The translator converts supported syntax. It does not make swayward
configuration-compatible with sway, and it does not add missing runtime
features.

Swayward's IPC tests compare live replies with captured sway fixtures, but they
do not verify every scalar value, request, event change, or byte-level JSON
encoding. Read [Testing and conformance](https://github.com/swayward-wm/swayward/wiki/Testing-and-Conformance)
before relying on an untested client behavior.
