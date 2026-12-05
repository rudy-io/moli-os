# Matter-rust patch status

Checked 2026-11-15 against upstream `phunapps/matter-rust` main at
`c59b61fdd7cf0b9cfcd3b1257cb87f336e59a48d`.

The three commits below fix real issues, but **are not directly applicable to
that upstream revision**. They were prepared on top of the four controller
fixes recorded in `../MOLI-PROVENANCE.md` (`9c8c323`, `130d07a`, `429350c`,
`d80b1a3`) and Moli's local API adaptations (absolute-deadline methods and
strict response parsers). A dry-run of `git am` against the upstream checkout
failed on patch 1 in `actor.rs` and `node.rs`; therefore no upstream PR was
opened. Rebase the prerequisites first, then regenerate and test each focused
patch against the resulting upstream base.

```
0001-outcome-unknown.patch           fix(controller): report an unknown outcome when the deadline fires after queueing, including an Operational reply delivered after expiry
0002-duplicate-writes.patch          fix(controller): refuse duplicate write paths before sending
0003-suppressed-chunked-report.patch fix(controller): reject a suppressed response that promises more chunks
```

The saved series can be applied only to a `matter-rust` tree that already
carries those adaptations:

```sh
git am 0001-outcome-unknown.patch 0002-duplicate-writes.patch 0003-suppressed-chunked-report.patch
```

## What was checked locally

- `git am` of the three patches on the vendored tree from before these fixes:
  clean, three commits created.
- The resulting tree is identical, file by file, to `crates/` here after the
  fixes were applied in Moli. Only `MOLI-PROVENANCE.md`, a Moli file, is not
  part of the series.
- Each step compiles alone: `cargo check -p matter-controller
  --no-default-features` passes without a warning after commit 1 and after
  commit 2, so the series is bisectable.
- The regressions added are the ones already in the tree:
  `deadline_node_apis_abandon_queued_work` (updated for the new variant),
  `a_duplicate_write_path_is_refused_before_sending`,
  `a_queued_request_never_answered_reports_an_unknown_outcome`, and
  `a_suppressed_chunked_report_is_rejected_instead_of_left_open`.

## Upstream follow-up

The next upstream work is to agree on and land the prerequisite deadline-aware
controller APIs and strict response parsing (or replace the patches with
upstream-native equivalents). Then rebase this series, run the focused
controller/interaction tests on upstream main, and submit only patches that
apply cleanly and stand alone. The refreshed patch 1 must also classify a reply
channel that closes after queue acceptance and malformed responses (including
timed invokes) as `OutcomeUnknown`; Moli's current vendored tree has regressions
for these cases. Do not send this snapshot as-is.

## Scope

No breaking API change: `Error` is `#[non_exhaustive]`, `OutcomeUnknown` is one
more variant, and existing method signatures are unchanged. The only behaviour
that changes is the ambiguous one: a deadline that elapses after the request was
queued no longer presents itself as a plain failure.

## The BLE link series (0004, 0005)

Two more adaptations, for adding a Thread device through the Bluetooth of the
screen showing Moli's interface. Unlike 0001–0003 they do not depend on the
deadline-aware APIs: they apply to the vendored tree as it was before them
(Moli `be12864`) once `crates/matter-ble` is restored verbatim from upstream
`c59b61fdd7cf0b9cfcd3b1257cb87f336e59a48d` (last upstream change to that crate:
`e42aa48`):

```
0004-matter-ble-sans-io.patch     chore(ble): keep only the sans-IO BTP core of matter-ble
0005-commission-over-link.patch   feat(controller): commission over a caller-supplied message link
```

```sh
git -C <upstream-checkout> archive c59b61fdd7cf0b9cfcd3b1257cb87f336e59a48d crates/matter-ble | tar -x
git add -A && git commit -m "matter-ble exported verbatim from upstream c59b61f"
git am MOLI-PATCHES/0004-matter-ble-sans-io.patch MOLI-PATCHES/0005-commission-over-link.patch
```

Checked when they were recorded:

- `advert.rs`, `handshake.rs`, `session.rs` and `error.rs` are byte for byte the
  upstream files; 0004 only removes `central.rs`, shortens `lib.rs`,
  `README.md` and `Cargo.toml`, and lists the crate in the workspace.
- `git am` of both patches on that base is clean, and the result is identical,
  file by file, to the vendored tree here (Moli's `MOLI-*` files aside).
- 0005 adds `link_commission.rs` with its two tests
  (`messages_cross_the_link_whole`, `a_closed_link_is_a_broken_pipe`); the
  BLE commissioning driver it calls is upstream's.

Proposing them upstream is welcome but not required: 0004 is a trim, and 0005
would need an upstream discussion about exposing a non-btleplug link.
