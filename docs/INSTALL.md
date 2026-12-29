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

Install from the flake:

```sh
nix profile install github:swayward-wm/swayward
```

Or add `github:swayward-wm/swayward` as a flake input and enable the NixOS
module (`nixosModules.default`).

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
