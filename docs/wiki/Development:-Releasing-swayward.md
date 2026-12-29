## Version and tag policy

`Cargo.toml` is the source of truth for the public version. Swayward uses
three-part Semantic Versioning. Add a hyphenated suffix for a prerelease, such
as `26.12.0-rc.1`. The version is `YY.MM.N`: `YY.MM` names the niri
release the line is based on, and `N` counts swayward releases on that base.
`docs/FORK-BASE.md` and the release notes name the exact niri base. The
[release lifecycle](https://github.com/swayward-wm/swayward/blob/main/docs/UPSTREAM.md#release-lifecycle)
defines the stages, from betas to patch releases.

Tag releases as `swayward-v<version>`, for example
`swayward-v26.12.0`. Do not use an unprefixed `v<version>` tag. The
repository retains niri tags and fetches new niri tags for every upstream
merge, so an unprefixed swayward tag can collide with an upstream tag.

The GitHub release list is the changelog. The release workflow generates the
commit list between swayward tags. Before you publish the draft, add a short
summary of user-visible changes and known limitations. Do not maintain a
second changelog file that can disagree with the releases.

## Prepare the release commit

1. Update `[workspace.package].version` in `Cargo.toml`.
2. Run `cargo check --workspace` to update the workspace package versions in
   `Cargo.lock`.
3. Update the swayward dependency pins in workspace manifests, and
   `SWAYWARD_VERSION` in `swayward-ipc/src/version.rs`: the Cargo version, or
   `beta1` or `rc1` for a prerelease `-beta.1` or `-rc.1`.
4. Set `pkgver` in `contrib/PKGBUILD`. For a prerelease, remove the hyphen
   and dots from its suffix (`26.12.0-rc.1` becomes `26.12.0rc1`) so Arch
   sorts it before `26.12.0`. Keep `_tagver` equal to the Cargo version.
5. Run `makepkg --printsrcinfo > .SRCINFO` from `contrib/` in an Arch
   environment.
6. Update public examples that pin the `swayward-ipc` release tag.
7. Run the consistency check:

   ```sh
   ./contrib/check-release-consistency "swayward-v$(
       python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml", "rb"))["workspace"]["package"]["version"])'
   )"
   ```

The check compares the requested tag with `Cargo.toml`, `Cargo.lock`, the
workspace dependency pins, `SWAYWARD_VERSION`, `contrib/PKGBUILD`,
`contrib/.SRCINFO`, and the RPM spec's tag-derived version.

Commit and review these changes before the final audit. Do not change the
release commit after the audit.

## Run the preflight

Run the full gate and confirm each result:

```sh
cargo test --all
cargo clippy --all --all-targets
cargo +nightly fmt --all --check
./contrib/coverage-report --check
./contrib/test-release-consistency
./contrib/sync-github-wiki --check-published
```

`coverage-report --check` must report 0 violations. Use nightly for the
formatting check; stable reports a false clean.

`sync-github-wiki --check-published` fails when the published wiki disagrees
with the repository. Run `./contrib/sync-github-wiki` to republish, then rerun
it. The release workflow runs the same check, so a stale wiki blocks the
release. Offline the command skips, except in CI, where it fails; run it with
network access.

Check that no wiki page still says `Since: next release`. The release workflow
fails if one does. niri's pages use that phrase for options it has not yet
released, so replace it with the release that ships them.

## Cut the release

Releases are cut from the release line's branch, `release/<YY.MM>` (for
example `release/26.12`). Create it from `main` for a new line; it is
protected against force-push and deletion. It follows `main` until the line's
first release candidate. After that, fixes land on the branch, cherry-picked
from `main` or forward-ported to it, and the branch is never rebased onto niri
(see [docs/UPSTREAM.md](https://github.com/swayward-wm/swayward/blob/main/docs/UPSTREAM.md#release-lifecycle)).

After the final audit, confirm that the release commit is the audited commit
on the release branch and the working tree is clean. Creating the release
tag is the final source mutation:

```sh
version=$(python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml", "rb"))["workspace"]["package"]["version"])')
./contrib/check-release-consistency "swayward-v$version"
git status --short                    # must print nothing
git tag -s "swayward-v$version" -m "swayward $version"
git push origin "swayward-v$version"
```

Do not amend the commit, move the tag, or merge another change after this
point.

Run the **Prepare release** workflow from the Actions tab. Select the tag you just pushed as the workflow ref and enter the version without
`swayward-v`. The workflow rejects any other ref or inconsistent version. It
builds and tests on the target distributions, then drafts a GitHub release
with generated release notes and the files below. A version with a prerelease
suffix is drafted as a GitHub prerelease.

The files are:

- the source tarball with vendored dependencies, for distribution builders;
- an Ubuntu 24.04 `x86_64` binary tarball and its `sha256` sum;
- an Ubuntu 24.04 `.deb`;
- one `.rpm` for each supported Fedora release, currently 44 and 45;
- an Arch Linux `.pkg.tar.zst`.

The package jobs install their artifact in a separate clean job and run both
`swayward --version` and `swaywardmsg --version`, failing if either reports
`unknown commit`. The draft is created only after every installation check
passes.

The workflow builds on `ubuntu-24.04`, and the binary tarball targets that
distribution rather than Linux in general. The runner's glibc 2.39 becomes
the minimum version. The binary also links `libdisplay-info.so.1`, which
Ubuntu 24.04 provides. Ubuntu 22.04 and Debian 12 provide no
`libdisplay-info` package, and Debian 13 provides `.so.2`. Building on an
older runner does not fix these constraints. Wider support needs static
linking or builds for each distribution.

Fedora supports two releases at a time, so the RPM jobs run a matrix over both
and name each artifact after the release that built it. When Fedora ships a new
version, update the `fedora` matrix in the `build-rpm` and `verify-rpm` jobs and
the release list on [Getting started](./Getting-Started.md). A release that is
end of life must not stay in the matrix. The spec pins no Fedora version, so
this is a workflow change rather than a packaging change.

Review the generated release notes. Add a short summary of user-visible
changes and known limitations, then publish the draft. Do not change the tag
or its commit.

## Update external package repositories

After it drafts the release, the workflow publishes the Ubuntu and Arch
packages to the APT and Pacman repositories and submits the RPM source to
Fedora Copr. It skips a repository whose secrets are not configured. For a
version with a prerelease suffix it publishes only when you select
`publish_prerelease`. Publication does not wait for you to publish the draft.

Two channels are manual:

- **AUR**: publish the checked `contrib/PKGBUILD` and `contrib/.SRCINFO` to
  the AUR. See [AUR.md](https://github.com/swayward-wm/swayward/blob/main/contrib/AUR.md).
- **nixpkgs**: once the tag exists, update `version` and the hashes in
  `packaging/nixpkgs/package.nix`. The flake needs no change, because it tracks
  the repository.

## Publish swayward-ipc

`swayward-ipc` is a library crate that other tools can use to speak sway's IPC
protocol. It is not on crates.io: its manifest sets `publish = false`, and
dependents use a release tag of this repository. To publish it, remove that
line and run:

```sh
cargo publish -p swayward-ipc
```
