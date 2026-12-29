## Install

### Which version should I use?

Use a release: a `swayward-v*` tag, which the packages below are built from,
or a line's `release/YY.MM` branch, such as `release/26.10`, for the latest
fixes on that line. `main` is the development branch and is not meant for
users. [Release
lifecycle](https://github.com/swayward-wm/swayward/blob/main/docs/UPSTREAM.md#release-lifecycle)
says how versions name their niri base and which lines get fixes.

### Packages

Prebuilt x86_64 packages are published to our live Linux package repositories
(Debian/Ubuntu APT, Arch Linux Pacman, and Fedora Copr — see
[docs/INSTALL.md](https://github.com/swayward-wm/swayward/blob/main/docs/INSTALL.md)
for copy-paste setup commands) and are also attached directly to each release on
the [releases page](https://github.com/swayward-wm/swayward/releases), where
`VERSION` is the release version.

| File | For |
|---|---|
| `swayward_VERSION_amd64.deb` | Ubuntu 24.04 |
| `swayward-VERSION-fedora44-x86_64.rpm` | Fedora 44 |
| `swayward-VERSION-fedora45-x86_64.rpm` | Fedora 45 |
| `swayward-VERSION-arch-x86_64.pkg.tar.zst` | Arch |
| `swayward-VERSION-ubuntu24.04-x86_64.tar.gz` | prebuilt binaries |

Fedora gets one RPM per supported release. Use the file matching your Fedora
version, which `cat /etc/fedora-release` reports.

Download the file for your distribution and install it:

```sh
sudo apt install ./swayward_VERSION_amd64.deb            # Ubuntu 24.04
sudo dnf install ./swayward-VERSION-fedora44-x86_64.rpm  # Fedora 44
sudo dnf install ./swayward-VERSION-fedora45-x86_64.rpm  # Fedora 45
sudo pacman -U ./swayward-VERSION-arch-x86_64.pkg.tar.zst
```

The binary tarball ships a `.sha256` file. Verify it before unpacking:

```sh
sha256sum -c swayward-VERSION-ubuntu24.04-x86_64.tar.gz.sha256
tar xzf swayward-VERSION-ubuntu24.04-x86_64.tar.gz
```

The tarball is built on Ubuntu 24.04 and needs GLIBC 2.39 or newer and
`libdisplay-info.so.1`. It is not a generic Linux build. A
`-vendored-dependencies.tar.xz` archive is also attached, for building offline
rather than installing.

With Nix, install a release on any supported Linux system:

```sh
nix profile install github:swayward-wm/swayward/swayward-vVERSION
```

On NixOS, consume `github:swayward-wm/swayward/swayward-vVERSION` as a flake
input (or `github:swayward-wm/swayward?ref=release/26.10` to follow a line's
fixes), and follow your system's `nixpkgs` so swayward links against the same
`glibc` as the host's `/run/opengl-driver` Mesa drivers:

```nix
inputs.swayward = {
  url = "github:swayward-wm/swayward/swayward-vVERSION";
  inputs.nixpkgs.follows = "nixpkgs";
};
```

Without `follows`, a host on a newer `glibc` than swayward's `flake.lock` can
fail to open the GPU render node (`MESA-LOADER: version 'GLIBC_2.xx' not found`).
The flake exports the `swayward` and `swayward-debug` packages, the optional
`swayward-swaymsg-shim` package (a `swaymsg` symlink to `swaywardmsg`), an
overlay, and a development shell.

See [docs/INSTALL.md](https://github.com/swayward-wm/swayward/blob/main/docs/INSTALL.md)
for full APT, Arch Pacman, Fedora Copr, and Nix installation instructions.

Run the compositor in a window from an existing Wayland session while testing.
From a source checkout, use the capped launcher:

```sh
contrib/dev-run.sh --release
```

The launcher builds swayward inside the `swayward-dev` distrobox container,
which `contrib/dev-container.sh` creates (see [Build
swayward](https://github.com/swayward-wm/swayward/blob/main/docs/BUILDING.md#build-on-an-immutable-host)).
It uses a private config and stops the nested compositor after 120 seconds.

If you installed swayward from a package, with Nix, or from your own build, run
`swayward` from your session instead; it opens as a nested window.

For a full session from a source checkout, run:

```sh
contrib/install-session.sh --config sway
```

The script converts `~/.config/sway/config`, installs the user-owned files, and
prints one `sudo install` command for the display-manager entry. Run that
command, log out, then select **Swayward (dev)**. Distribution packages install
the equivalent files listed in [Packaging swayward](./Packaging-swayward.md).
You can also run `swayward-session` from a TTY after installing a package.

> [!NOTE]
> swayward is beta. Keep another compositor or desktop session available so
> that you can recover from a startup or display failure.

## Configuration

swayward reads `~/.config/swayward/config.kdl`. The compositor writes the
default config the first time it starts, and for a source install
`contrib/install-session.sh` creates it before you log in. Until then,
`swayward validate` has no file to check; validate the shipped default with
`swayward validate -c resources/default-config.kdl`.

To migrate an existing sway config, run:

```sh
mkdir -p ~/.config/swayward
swayward-sway-to-kdl ~/.config/sway/config \
    >~/.config/swayward/config.kdl \
    2>~/.config/swayward/translation-warnings.txt
swayward validate -c ~/.config/swayward/config.kdl
```

Review `translation-warnings.txt` before you log in. From a source checkout,
use `contrib/sway-to-kdl` until you run `contrib/install-session.sh`.

See the [configuration introduction](./Configuration:-Introduction.md) after
the first run.

The config uses KDL and retains the inherited input, output, animation, window
rule, and layer rule blocks. Layout behaviour follows an i3-style nested tree,
not scrollable tiling. See [Layout configuration](./Configuration:-Layout.md).

## IPC tools

swayward exports `SWAYSOCK` and speaks sway's IPC protocol. Use the bundled
`swaywardmsg` client or an existing i3 or sway client library. `swaymsg` works
too if you have it. See [IPC](./IPC.md) for the currently implemented request
types.

## Desktop components

For file pickers, secrets, and screen sharing, install
`xdg-desktop-portal-gtk`, `xdg-desktop-portal-gnome`, and `gnome-keyring`.
Portals work only in a full
swayward session with `swayward-portals.conf` installed in
`/usr/share/xdg-desktop-portal/`; starting a source build directly from another
desktop does not set them up. GTK provides general desktop portals, while the
GNOME backend provides swayward's window picker and dynamic cast target.
`xdg-desktop-portal-wlr` is an optional,
less integrated ScreenCast and Screenshot fallback. The GNOME integration does
not support remote control or input injection. See [Important
software](./Important-Software.md).

A compositor session also needs a notification daemon, an authentication
agent, and usually a panel and launcher. Install the programs used by the
default config, a notification daemon such as mako, and xwayland-satellite
before your first login. On Fedora:

```sh
sudo dnf install foot fuzzel waybar swaylock mako xwayland-satellite
```

The default config starts Waybar. Waybar's `sway/workspaces` and `sway/mode`
modules work without a sway-specific config. X11 applications use
[xwayland-satellite](./Xwayland.md).

## Manual installation

See [Packaging swayward](./Packaging-swayward.md) for destination paths.
