# ADR 0010 — Keep the first coordinator local and durable

Accepted · Recorded 2026-12-12

## Context

A user needs a real local runner without an additional service to operate.
We need plan inspection, job cancellation and evidence after a hard stop.

## Alternatives

[GitHub Actions](https://docs.github.com/en/actions/concepts/workflows-and-actions/reusing-workflow-configurations)
separates step reuse and job reuse. A hosted queue would add availability
requirements. An always-running local daemon and socket would add lifecycle
management before we have a second runner. An in-memory queue loses evidence.
[SQLite WAL](https://www.sqlite.org/wal.html) allows concurrent status reads
while the CLI records work in a local database.

## Decision

Persist the coordinator in SQLite and activate it on demand per CLI command.
Use one exclusive local slot, monotonic attempt IDs and an in-process runner
interface. The VM owner is a child process. A workflow call is a graph
barrier. An action expands into steps sharing a job. Plan from a trusted Git
archive or the bundled Rust.js profile, with no generated repository files.

## Consequences

No resident daemon or service port. A second concurrent run reports busy.
Recovery happens on the next dev, recover or run. The durable runner identity
is local only. A future authenticated transport can replace the local handoff
and must add renewals and fencing for distributed leases. No changes to
workflow syntax are needed to add compatible workers.

[Current implementation](../DESIGN.md#m1-implementation)
