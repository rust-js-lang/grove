# ADR 0025 — Test Grove against public Rust.js on hosted runners

Accepted · 2026-12-13

## Context

The [hosted runner constraints](../docs/research/hosted-verification.md)
allow concurrent ARM64 work but exclude booting Grove's VMs on hosted Macs.

## Alternatives

Replaying only a synthetic transcript misses changes to Bun and the real
compiler. Giving pull requests access to private Macs or credentials would
expose those machines to arbitrary code.

## Decision

Run lightweight tests on changes. Offer a manual four-way corpus run for
main. Fix the public Rust.js revision in the workflow. Use read-only
permissions, SHA-pinned actions, fresh hosted jobs and short-lived logs.
Validate four corpus transcripts and the six-file transcript on macOS using Grove's archive selection,
partitioning and receipt parser. Reject mismatched revisions, owners of
the wrong partition, missing logs and non-passing cases.

## Consequences

Jobs pay for independent builds in elapsed time. Hosted evidence is
separate from worker qualification and local SQLite history. Keep real
VM, isolation and recovery checks on Apple hardware. Never attach a
private runner or release credentials to this workflow.
