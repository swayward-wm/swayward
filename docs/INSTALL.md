# Installing swayward

`swayward` is a Linux Wayland compositor. Prebuilt packages are published for
Ubuntu 24.04 (APT), Arch Linux (Pacman), Fedora (Copr), Nix, and GitHub
Releases.

## Ubuntu 24.04 (APT)

Signed APT repository (Ubuntu 24.04 only, `amd64`). The package needs
that release's `libdisplay-info.so.1`:

```sh
curl -fsSL https://martintrojer.github.io/apt/martintrojer.gpg \
  | sudo tee /usr/share/keyrings/martintrojer.gpg >/dev/null

cat <<'EOF' | sudo tee /etc/apt/sources.list.d/martintrojer.sources >/dev/null
Types: deb
URIs: https://martintrojer.github.io/apt
Suites: stable
Components: main
Signed-By: /usr/share/keyrings/martintrojer.gpg
EOF

sudo apt update
sudo apt install swayward
```

## Arch Linux (Pacman)

Signed Pacman repository (works natively with `pacman`, `paru`, and `yay`):

```sh
curl -fsSL https://martintrojer.github.io/arch/martintrojer.asc | sudo pacman-key --add -
sudo pacman-key --lsign-key 93E2ECB818B105C553936FE2D588210C663CD427

cat <<'EOF' | sudo tee -a /etc/pacman.conf >/dev/null

[martintrojer]
Server = https://martintrojer.github.io/arch/$arch
EOF

sudo pacman -Syu swayward
```

## Fedora (Copr)

```sh
sudo dnf copr enable martintrojer/swayward
sudo dnf install swayward
```

## Nix / NixOS

Install from the flake (where `VERSION` is the release version, e.g. `26.12.0`):

```sh
nix profile install github:swayward-wm/swayward/swayward-vVERSION
```

The flake provides `swayward`, `swayward-debug`, `swayward-swaymsg-shim`, a
NixOS module, and a dev shell (`nix flake check` runs the tests that work in the
Nix sandbox).

### NixOS module

`nixosModules.default` installs the package and wires up a session:

```nix
{
  inputs.swayward.url = "github:swayward-wm/swayward/swayward-vVERSION";

  outputs = { nixpkgs, swayward, ... }: {
    nixosConfigurations.host = nixpkgs.lib.nixosSystem {
      modules = [
        swayward.nixosModules.default
        {
          nixpkgs.hostPlatform = "x86_64-linux";
          programs.swayward.enable = true;
        }
        ({ pkgs, ... }: {
          # X11 applications need the satellite compositor on PATH.
          environment.systemPackages = [ pkgs.xwayland-satellite ];
        })
      ];
    };
  };
}
```

`programs.swayward.enable` installs the package, registers the session with the
display manager, ships its systemd user units, and configures `xdg.portal` from
the package's `swayward-portals.conf` together with both backends that file
names: `xdg-desktop-portal-gnome` for screenshots, screencasts, and global
shortcuts, `gnome-keyring` for secrets, and `xdg-desktop-portal-gtk` as the
fallback (with `RemoteDesktop` disabled). Your own `xdg.portal.extraPortals`
entries merge with the shipped list; everything else it turns on (polkit,
gnome-keyring, `dconf`, `hardware.graphics`) is `lib.mkDefault`, so your own
settings win.

| Option | Default | Effect |
|---|---|---|
| `package` | the flake's `swayward` | which build to install; the flake's own, so it does not follow your nixpkgs pin |
| `swaymsgShim` | `false` | add the `bin/swaymsg` symlink for scripts that call sway's client by name |

Leave `swaymsgShim` off when `sway` is installed too: both provide
`bin/swaymsg`, and the two collide in `environment.systemPackages`.

## GitHub Releases

Prebuilt `.deb`, `.rpm`, `.pkg.tar.zst`, and Ubuntu tarballs (with `.sha256`
checksums) are attached to every release on the
[Releases page](https://github.com/swayward-wm/swayward/releases).

## From source

```sh
git clone https://github.com/swayward-wm/swayward.git
cd swayward
cargo build --release --locked
```

See [Getting started](https://github.com/swayward-wm/swayward/wiki/Getting-Started)
for session setup and configuration.
