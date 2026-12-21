# Fork base

swayward is a fork of niri, based on upstream main at commit f40fc5c9a478ef152de3000d48d84c47c807452d (2026-12-21).

Upstream source: the Git remote named `upstream`.

Full niri history is preserved, so `git blame` and `git log --follow` reach niri's original commits. That archaeology is the point: inherited backend code carries its original rationale.

This base is 385 commits *after* the `v26.04` tag, so it is a commit rather
than a release. That is deliberate: rebasing back onto `v26.04` would discard
upstream fixes we depend on. See [Upstream strategy](UPSTREAM.md).

To follow a later niri release (the next target must be a tag after
f40fc5c9), use the merging-rebase described in [Upstream strategy](UPSTREAM.md):

    contrib/merging-rebase --apply vXX.YY

`swayward --version` prints this base from `NIRI_BASE` in `src/utils/mod.rs`.
Update it with this file; a test fails while the two disagree.

See [Divergence from upstream niri](DIVERGENCE.md) for every edit to an
inherited file.
