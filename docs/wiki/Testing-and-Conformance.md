swayward is tested in layers: unit and headless compositor tests on every
push, randomized layout and IPC suites, a nightly live soak against release
builds, i3's own test suite run unchanged, and a separate oracle that
compares swayward's IPC replies with real sway 1.12. This page is the single
reference for all of it. Other pages link here instead of quoting test counts.

Every number on this page comes from a command, named next to it; rerun the
command for the current value. The oracle and coverage tables are generated,
and `contrib/fast-gate` fails if one differs from its source.
The oracle figures are those recorded at the oracle revision pinned in
[`tests/oracle.toml`](https://github.com/swayward-wm/swayward/blob/main/tests/oracle.toml).
They measure the swayward commit named in that oracle's `pins.toml` against
sway 1.12.

## Where each check runs

| Check | Local | CI on every push ([`ci.yml`](https://github.com/swayward-wm/swayward/blob/main/.github/workflows/ci.yml)) | Nightly ([`live-soak.yml`](https://github.com/swayward-wm/swayward/blob/main/.github/workflows/live-soak.yml)) |
|---|---|---|---|
| Rust unit and headless tests | `cargo test --all` | `test` job | |
| Slow and randomized tests | `RUN_SLOW_TESTS=1 PROPTEST_CASES=20000` | `randomized-tests` job, 200,000 cases, release build | |
| In-process i3 suite (green files) | `cargo test --all` | `test` job | |
| Live IPC soak | `contrib/live-ipc-soak` | | 1 and 2 headless outputs |
| Black-box oracle runs | `contrib/sway-ipc-run`, `contrib/i3-suite-run` in the oracle | | |
| Clippy and rustfmt | `./contrib/fast-gate` | `clippy`, `rustfmt` jobs | |
| MSRV and feature combinations | `nix develop .#msrv -c cargo check --all-targets`, the `cargo check` / `cargo build` feature matrix in [`ci.yml`](https://github.com/swayward-wm/swayward/blob/main/.github/workflows/ci.yml) | `msrv`, `build` jobs | |
| Internal-link, divergence, coverage and census checks | `./contrib/fast-gate` | `internal-links` job | |
| Wiki links, sway-to-kdl, release metadata | `./contrib/sync-github-wiki --check`, `python3 contrib/test-sway-to-kdl.py`, `./contrib/test-release-consistency` | `wiki-links`, `sway-to-kdl`, `release-consistency` jobs | |
| Visual tests | `cargo run -p swayward-visual-tests` | `visual-tests` job (build only) | |

`./contrib/fast-gate` runs, in order: nightly `cargo fmt --check`,
`contrib/check-rustfmt-fragments`, `cargo clippy --all --all-targets -- -D warnings`,
`cargo test --all`, `contrib/check-internal-links`, `contrib/check-divergence`,
`contrib/coverage-report --check`, `contrib/coverage-report --check-doc`,
`contrib/i3-suite-summary --check`, `contrib/test-census --check-doc`, and
`python3 contrib/test-i3-suite-summary.py`. When the diff against `${FAST_GATE_BASE:-origin/main}` touches
`src/layout/`, it also runs both slow layout gates at 20,000 cases; when it touches `contrib/sway-to-kdl*`, `contrib/test-sway-to-kdl.py`,
`swayward-config/`, `src/tests/i3_conformance/`, `src/tests/i3_conformance.rs`,
`tests/i3/`, or `contrib/coverage-report`, it runs the i3 pass ratchet. It
does not run the MSRV check, the feature-combination matrix, the sway-to-kdl
translator tests, the wiki-link check or the release-consistency check; those
run in CI, or locally with the commands in the table above.

Black-box oracle runs start real sway and swayward binaries and take hours
across the full corpus, so they run outside CI against pinned commits.

## Inherited niri unit tests

Swayward is based on niri `v26.12` (`916ab0ab`)
([`docs/FORK-BASE.md`](https://github.com/swayward-wm/swayward/blob/main/docs/FORK-BASE.md)).
The niri test suite came with it, and most of it survives. To count how many
tests the fork base had, how many still exist here, and which were removed, run
`contrib/test-census --inherited <dir>` in the dev container. It checks out
the fork base in `<dir>`, lists its tests with `cargo test -- --list`, and
prints the removed names.

Almost all of the removed tests checked niri's scrolling layout: column
widths, view offsets, and column moves between workspaces. Swayward replaced
that layout with i3's nested container tree, so those behaviours no longer
exist. The surviving tests cover rendering, animation, input, configuration,
protocols, and the parts of window management swayward kept.

## Slow and randomized layout tests

These suites run zero or few cases unless `RUN_SLOW_TESTS` is set.

| Test | Without `RUN_SLOW_TESTS` | With it |
|---|---|---|
| `layout::tests::random_operations_dont_panic` | 0 cases | `PROPTEST_CASES` cases |
| `layout::tiling_tree` property tests | 16 cases | `PROPTEST_CASES` cases |
| `tests::ipc::property::random_commands_preserve_compositor_and_ipc_invariants` | 0 cases | `PROPTEST_CASES` cases |
| `tests::client_protocol_fuzz` | 16 cases | `PROPTEST_CASES` cases |

Run them locally with:

```sh
RUN_SLOW_TESTS=1 PROPTEST_CASES=20000 cargo test -p swayward --lib tiling_tree
RUN_SLOW_TESTS=1 PROPTEST_CASES=20000 cargo test --release -p swayward --lib random_operations_dont_panic
```

CI's `randomized-tests` job runs every test with `RUN_SLOW_TESTS=1` and
`PROPTEST_CASES=200000` in release mode.

`random_operations_dont_panic` comes from niri. Swayward rewrote its operation
set for the tree layout, so it now exercises splits, tabs, stacks, floating
groups, and workspace moves. It also checks the tree's invariants after every
operation.

### Regression seeds

When a randomized test fails, proptest records the failing case as a `cc` line
under `proptest-regressions/`. Every later run replays those seeds first.

<!-- test-census:seeds generated by contrib/test-census; do not edit by hand -->
| Seed file | Seeds |
|---|---:|
| `proptest-regressions/layout/tests.txt` | 55 |
| `proptest-regressions/tests/ipc/property.txt` | 16 |
| `proptest-regressions/layout/tiling_tree/tests/properties.txt` | 4 |
| `proptest-regressions/ui/mru/tests.txt` | 1 |
| `proptest-regressions/tests/client_protocol_fuzz.txt` | 0 |
<!-- end test-census:seeds -->

Command: `contrib/test-census --write-doc`. `contrib/fast-gate` runs
`--check-doc`, so a stale seed count fails the gate.

A fixed failure gets both its seed line and a named regression test that holds
the shrunk operation sequence. The seed reproduces the generated case. The
named test records the minimal behaviour and stays readable when the generator
changes.

## Swayward unit and headless tests

The workspace has four crates: `swayward`, `swayward-ipc`,
`swayward-config` and `swayward-visual-tests`. Most of the tests are in the
`swayward` crate, grouped by area:

| Area | What it covers |
|---|---|
| `tests::ipc` | Sway IPC requests, replies, events, and commands over a real socket |
| `layout` | The container tree, workspaces, floating, and fullscreen |
| `tests::i3_conformance` | The in-process i3 suite runner and its validation |
| `tests::floating`, `tests::floating_sway` | Floating placement and sizing |
| `utils` | Shared helpers |
| `tests::layer_shell` | Layer-shell clients |
| other `tests::` modules | Headless protocol and window-management tests, including xdg-shell, border resize, session lock, screencopy, output management, and client protocol fuzzing |
| other modules | Unit tests for input, IPC helpers, UI, commands, protocols, animation, backend, D-Bus, and CLI |

For the current counts per crate and per area, run `contrib/test-census` in
the dev container. It lists tests with `cargo test -- --list`, so it counts
what cargo runs.

The tests under `src/tests/` start a real compositor in the test process and
connect real `wayland-client` clients to it. No nested session or display is
needed, so CI runs them. IPC tests talk to a private socket created for each
test. They never touch the session's `SWAYSOCK`.

Many IPC tests compare whole replies with values captured from real sway 1.12.
[IPC oracle coverage](https://github.com/swayward-wm/swayward/blob/main/docs/IPC_ORACLE_COVERAGE.md)
records which mutations these tests catch, and which parts of each reply they do
not check.

## Fuzzing and property tests

| Test | Input | What must hold |
|---|---|---|
| `random_operations_dont_panic` | Random layout operations | No panic, and the tree invariants hold after each operation |
| `random_commands_preserve_compositor_and_ipc_invariants` | Random sway commands on two outputs | The tree invariants hold. `GET_TREE` and `GET_WORKSPACES` parse, every mapped window appears once, and every focus ID is live. |
| `client_protocol_fuzz` | Random xdg-toplevel requests from a real client | Each request gets its expected outcome |
| `contrib/live-ipc-soak` | Command fuzz, wire fuzz, and random commands with output hotplug, against a release build | Every request gets a reply, and the compositor log has no `ERROR` or panic |

The nightly soak runs 10,000 random commands after 200 seeds each of command
fuzz and wire fuzz, once with one headless output and once with two. A failed
job uploads the probe and compositor logs.

The oracle's own command-fuzz and wire-fuzz corpora are described in
[Sway IPC snapshots](#sway-ipc-snapshots).

## Sway IPC snapshots

The [sway IPC oracle](https://github.com/swayward-wm/sway-ipc-oracle) is a
separate repository. It compares swayward's IPC replies and events with
captures from the pinned sway build, using the same black-box runners it uses
for sway itself. Each corpus starts
a fresh compositor per scenario, normalizes values that legitimately vary
between runs, and compares the rest exactly.

<!-- i3-suite-summary:sway-ipc generated from the pinned oracle; do not edit by hand -->
Oracle [`a5214391`](https://github.com/swayward-wm/sway-ipc-oracle/tree/a5214391565f55b760dcf867c209b2f09d4ca063), swayward snapshot `swayward-7969db65`. The sway 1.12 column replays sway's own captures as a self-check.

| Corpus | Scope | sway 1.12 self-check | swayward match | swayward mismatch | swayward unstable | swayward n.a. |
|---|---|---|---:|---:|---:|---:|
| Hand-picked state scenarios | 566 captures, 4,987 rows | 4,986 match, 1 mismatch | 4,970 | 17 | 0 | 0 |
| Events | 45 captures, 45 rows | 45 match | 44 | 1 | 0 | 0 |
| i3-derived states | 416 states, 4,160 rows | 4,160 match | 4,157 | 3 | 0 | 0 |
| Random sequences | 500 seeds × 20 steps | 500 match | 467 | 33 | 0 | 0 |
| Command fuzz | 195 cases | 195 match | 195 | 0 | 0 | 0 |
| Wire fuzz | 10 cases | 10 match | 6 | 4 | 0 | 0 |

Every swayward mismatch is classified in the oracle's `sway-ipc/classifications/`.
<!-- end i3-suite-summary:sway-ipc -->

Command: `contrib/i3-suite-summary`. The sway column replays sway's own
captures, which shows the normalization does not hide real differences
between two runs of one compositor. Its one state mismatch comes from a sway
capture taken with different font metrics; the oracle's results page explains
it. Each
classification row records a mismatch as a bug, a declared deviation, or a
harness issue.

Normalization rules live in the oracle's `sway-ipc/normalize.toml`. Every
ignored field there has a written reason. Examples are node IDs, process IDs,
backend output names, and rectangle sizes that depend on font metrics.

To compare a local build against one scenario or seed, run the oracle runner
from an oracle checkout:

```sh
./contrib/sway-ipc-run --compositor swayward --binary <path> --scenario <name>
./contrib/sway-ipc-run random --compositor swayward --binary <path> --seeds 3,17
```

`contrib/targeted-oracle` in the swayward repository selects the scenarios and
seeds that a change can affect.

## Context: i3's own test suite

Sway has no conformance suite of its own, so i3's supplies many of the
scenarios above. The oracle also runs it directly: it holds i3's upstream Perl
tests unchanged, plus the adapters that run them against i3, sway, and
swayward. A test you can edit to pass is not evidence, so swayward never edits
these files.

The adapter replaces X11 window creation with real Wayland clients. It does not
rewrite assertions.

### Black-box run

The oracle runs each compositor as a separate process and records every
assertion. Sway 1.12's figures, from the same oracle revision and stable
filter, are in its own block on the oracle's results page.

<!-- i3-suite-summary:i3-suite generated from the pinned oracle; do not edit by hand -->
Oracle [`a5214391`](https://github.com/swayward-wm/sway-ipc-oracle/tree/a5214391565f55b760dcf867c209b2f09d4ca063), swayward snapshot `swayward-7969db65`, stable filter over 3,755 assertions:

| Compositor | pass | skip | fail | unreached | unstable | flaky | total |
|---| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| swayward `7969db65` | 1,464 | 12 | 786 | 1,469 | 0 | 24 | 3,755 |

swayward review: 2,267 non-pass rows; 2,191 verified, 76 unverified, 70 of them unclassified.

Each compositor, sway 1.12 included, has its own block on the oracle's [results page](https://github.com/swayward-wm/sway-ipc-oracle/blob/a5214391565f55b760dcf867c209b2f09d4ca063/docs/results.md).
<!-- end i3-suite-summary:i3-suite -->

Command: `contrib/i3-suite-summary`.

Sway does not pass most of i3's suite either, because many assertions test i3
itself: its X11 window manager, config parser, bar, in-place restart, or tree
nodes that sway does not expose. The oracle's
[results](https://github.com/swayward-wm/sway-ipc-oracle/blob/main/docs/results.md)
page gives each compositor its own block, with its interpretive buckets, the
rows its labels set aside, and the asymmetries between the views.
[Reading the i3 suite results](https://github.com/swayward-wm/swayward/blob/main/docs/I3_SUITE_RESULTS.md)
explains the columns.

### In-process run

Swayward also runs the same unchanged files inside its own test process. The
fully green files gate every push; the slow CI job checks that the other files
keep their recorded passes.
[`tests/i3/coverage.toml`](https://github.com/swayward-wm/swayward/blob/main/tests/i3/coverage.toml)
is the source of truth: one row per file, with every documented skip itemized
and the failing and unreached assertions counted.

<!-- coverage-report generated from tests/i3/coverage.toml; do not edit by hand -->
| Measure | Count |
|---|---:|
| Files | 242 |
| Fully green files | 95 |
| Declared assertions | 3,298 |
| Pass | 1,960 |
| Documented skip | 930 |
| Fail | 352 |
| Unreached | 56 |
<!-- end coverage-report -->

Command: `contrib/coverage-report`.

A documented skip cites the sway source that makes the assertion inapplicable,
or the exact harness premise it cannot meet.
`contrib/coverage-report --check` fails on an undocumented skip. Failing and
unreached assertions are counted per file and are open work.

`cargo test --all` runs the fully green files. To check that no other file lost
a pass, run the ratchet:

```sh
RUN_SLOW_TESTS=1 cargo test -p swayward --lib i3_conformance_non_green -- --nocapture
```

Count a single file's assertions with `contrib/tap-count`, never by hand. Only
the first unindented TAP plan counts.

## Intentional differences from sway

[Known deviations](https://github.com/swayward-wm/swayward/blob/main/docs/KNOWN_DEVIATIONS.md)
lists every user-visible difference from sway, with the sway source it departs
from. The tests encode these in three ways:

- **A documented skip** in `tests/i3/coverage.toml`, when an i3 assertion
  checks behaviour that sway and swayward deliberately do not share.
- **A swayward test that pins the difference.** For example, malformed IPC
  frames get a failure or a closed socket where sway waits forever. The wire
  fuzz tests assert swayward's reply.
- **A recorded oracle mismatch.** All four wire-fuzz mismatches are that same
  deliberate safety change, and Known deviations names each case.

The design rule on the wire is that a request is answered exactly as sway
answers it, or it returns `{"success": false}`, never a sway-shaped reply with
different content. `GET_CONFIG` is the example: sway returns its config file,
swayward's config is KDL, so the request is refused rather than approximated.
The sway IPC table above counts the replies that still differ, and the
sentence under it names any not yet classified as a bug, a declared deviation,
or a harness issue.

## Other checks

- **Visual tests.** `swayward-visual-tests` is a GTK app that renders
  hard-coded scenes with the real layout and rendering code and mock windows.
  A person inspects them. CI only builds it.
- **Window-opening snapshots.** `tests::window_opening` compares the configure
  sequence for each window-rule combination against the `insta` snapshots in
  `src/tests/snapshots/`.
- **No panics in the IPC library.** `swayward-ipc` parses untrusted client
  input. Its library code denies `unwrap`, `expect`, unchecked indexing and
  slicing, and explicit panics through crate-level Clippy lints.
- **Repository checks.** `contrib/check-divergence` requires a ledger entry for
  every edited niri file. `contrib/check-internal-links` keeps public docs from
  linking to internal notes. `contrib/sync-github-wiki --check` resolves wiki
  links. `contrib/command-census --check` validates the sway command census
  and the figures quoted from it. `contrib/coverage-report --check` validates
  the i3 coverage ledger.
- **Formatting.** rustfmt runs on the nightly toolchain, because
  `rustfmt.toml` uses nightly-only options.
