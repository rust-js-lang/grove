# ADR 0022 — Verify the corpus harness alongside its cases

Accepted · 2026-12-13

## Context

A filtered shard can pass without the tests that exercise the harness
itself. Rust.js includes [14 controls](../docs/research/corpus-controls.md)
at the reviewed revision. Some deliberately supply broken programs to
check that the harness catches them.

## Alternatives

Running test/corpus.test.ts as a selected file gives a Bun total without
independent membership evidence. Discovering expected titles from its
own output would miss a deleted control. Parsing arbitrary TypeScript on
the coordinator would expand the trusted code surface.

## Decision

Keep a reviewed list of control titles in Grove. Use the same archived
case selection for targeted and complete runs. Use `--all` to unset
RUST_JS_CASES for independent discovery by Rust.js. Use `--with-controls`
to run the assigned list. Neither uses a Bun filter. Stream the
single test file to the bounded console. Preserve the exact file heading,
positive total, zero failure and successful exit requirements. Compare
all passing titles against the manifest, consuming each case and control
once regardless of order. The named path requires workspace qualification.

## Consequences

A changed control title requires review. Repeating the option across
shards repeats the controls. The targeted default remains available.
A clean receipt proves these test results at this revision. Other Rust.js
suites and the rest of CI require separate evidence.
