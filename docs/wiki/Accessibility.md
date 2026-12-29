## Screen readers

<sup>Since: 25.08</sup>

swayward has basic support for screen readers (specifically, [Orca](https://orca.gnome.org)) when running as a full desktop session, i.e. you need to start swayward through a display manager or through `swayward-session`.
To avoid conflicts with an already running compositor, swayward won't expose accessibility interfaces when started as a nested window, or as a plain `/usr/bin/swayward` on a TTY.

We implement the `org.freedesktop.a11y.KeyboardMonitor` D-Bus interface for Orca to listen and grab keyboard keys, and we expose the main swayward UI elements via [AccessKit](https://accesskit.dev).
Specifically, swayward will announce:

- workspace switching, for example it'll say "Workspace 2" when you switch to the second workspace;
- the exit confirmation dialog (appears on <kbd>Super</kbd><kbd>Shift</kbd><kbd>E</kbd> by default);
- the <kbd>Alt</kbd><kbd>Tab</kbd> window switcher, where it will announce the selected window title (the switcher is off in the shipped config; see [Recent windows](./Configuration:-Recent-Windows.md));
- entering the screenshot UI;
- whenever a config parse error occurs;
- the important hotkeys list (for now, as one big announcement without tab navigation; appears on <kbd>Super</kbd><kbd>Shift</kbd><kbd>/</kbd> by default).

Watch with sound on.

<video controls src="https://github.com/user-attachments/assets/afceba6f-79f1-47ec-b859-a0fcb7f8eae3">

https://github.com/user-attachments/assets/afceba6f-79f1-47ec-b859-a0fcb7f8eae3

</video>

Make sure [Xwayland](./Xwayland.md) works, then run `orca`.
The default config binds <kbd>Super</kbd><kbd>Alt</kbd><kbd>S</kbd> to toggle Orca, which is the standard key binding.

<sup>Since: 26.12</sup> We also implement the `org.freedesktop.a11y.PointerLocator` D-Bus interface that lets screen readers query the mouse pointer position relative to a window.

<sup>Since: 26.12</sup> The `focus-panel-next` and `focus-panel-previous` actions will switch focus between layer-shell panels.
The chain includes panels that accept on-demand keyboard focus, and cycles back to windows at the end.
These actions are not bound by default. To use niri's <kbd>Ctrl</kbd><kbd>Alt</kbd><kbd>Tab</kbd> and <kbd>Ctrl</kbd><kbd>Alt</kbd><kbd>Shift</kbd><kbd>Tab</kbd>, add the binds:
```kdl
binds {
    Ctrl+Alt+Tab { focus-panel-next; }
    Ctrl+Alt+Shift+Tab { focus-panel-previous; }
}
```

Note that there are some limitations to swayward's accessibility support:

- You need to have a screen connected and enabled. Without a screen, swayward won't give focus any window. This makes sense for sighted users; the right behaviour for accessibility purposes is an open question, and may be better solved with virtual monitors.
- You need working EGL (hardware acceleration).
- We don't have screen curtain functionality yet.

If you're shipping swayward and would like to make it work better for screen readers out of the box, consider the following changes to the default swayward config:

- Change the default terminal from foot to one that supports screen readers. For example, [GNOME Console](https://gitlab.gnome.org/GNOME/console) or [GNOME Terminal](https://gitlab.gnome.org/GNOME/gnome-terminal) should work well.
- Change the default application launcher and screen locker to ones that support screen readers. For example, [xfce4-appfinder](https://docs.xfce.org/xfce/xfce4-appfinder/start) is an accessible launcher. Likely, something GTK-based will work fine.
- Add some [`spawn-at-startup`](./Configuration:-Miscellaneous.md#spawn-at-startup) command that plays a sound which will indicate to users that swayward has finished loading.
- Add `spawn-at-startup "orca"` to run Orca automatically at swayward startup.

## Desktop zoom

There's no built-in zoom yet, but you can use third-party utilities like [wooz](https://github.com/negrel/wooz).

---

*This page is adapted from the niri documentation.*
