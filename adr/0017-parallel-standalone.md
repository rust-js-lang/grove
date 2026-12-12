# ADR 0017 — Dispatch independent standalone test files in batches

Accepted · 2026-12-13

## Context

The [single-Mac acceptance test](../DESIGN.md#acceptance-test) calls for
overlapping work, the same test membership with one or more machines,
and safe removal of a worker. A named runner already proves its own
compiler capability. The coordinator can now select more than one of
those identities for a single revision.

## Alternatives

Keep one focused Bun invocation for the fastest feedback when startup
dominates. Running several separate Grove commands would create different
runs and risk testing different revisions. A distributed queue would
require persistent membership and lease renewal.

## Decision

Introduce rust-js-shards with four independent jobs, each running one file
in a fresh guest. The same plan runs serially without a pool. An explicit
pool admits two to four owners, including the local machine only on request.
Accept selected certificates in any order and place jobs in requested order.
Never silently substitute a different worker.

Commit distinct leases together before dispatch. Use [scoped threads and
one writer](../docs/research/parallel-runners.md). Always drain sibling
receipts. Cancellation or uncertain cleanup stops subsequent batches.
A bounded output queue keeps a detached console from delaying receipt
writes. Check cancellation again after acquiring the final database writer.
Unverified cleanup takes precedence over cancellation. Idle workers
wait for a bounded first byte before switching to the transfer deadline.
Each unresolved lease requires its own owner to reconcile before the run
can become interrupted.

## Consequences

The CLI waits for all requested workers and remains in the foreground.
A lost link can leave some verified jobs and some unresolved leases.
No background service or speculative reassignment is introduced. This
initial pool excludes dependent graphs and large compiler guests.
