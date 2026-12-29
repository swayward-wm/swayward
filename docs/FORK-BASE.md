# Fork base

swayward is a fork of niri, based on niri `v26.12` at commit 916ab0abcf2f5cb1021fd9c8e10689c01908aa54 (2026-12-29).

Upstream source: the Git remote named `upstream`.

Full niri history is preserved, so `git blame` and `git log --follow` reach niri's original commits. That archaeology is the point: inherited backend code carries its original rationale.

This base is a niri release tag. The 26.10 line was based on commit 9e72e491,
93 commits after `v26.04`. See [Upstream strategy](UPSTREAM.md).

To follow a later niri release (the next target must be a tag after `v26.12`),
use the merging-rebase described in [Upstream strategy](UPSTREAM.md):

    contrib/merging-rebase --apply vXX.YY

`swayward --version` prints this base from `NIRI_BASE` in `src/utils/mod.rs`.
Update it with this file; a test fails while the two disagree.

See [Divergence from upstream niri](DIVERGENCE.md) for every edit to an
inherited file.
