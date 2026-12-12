# ADR 0018 — Plan the exact corpus membership from the selected commit

Accepted · 2026-12-13

## Context

The combined development check exercises a single corpus case. Reproducing
a change often requires other named cases. The [existing selector](../docs/research/corpus-selection.md)
already understands a file containing a preassigned set.

## Alternatives

A regex supplied to Bun cannot by itself certify membership. Listing the
working tree could include uncommitted sources absent from the guest.
Reimplementing the test runner would duplicate Rust.js policies.

## Decision

Resolve one or more explicit names or one deterministic shard against
the same Git archive the guest will receive. Require unique regular files
and reject missing inputs before dispatch. Include the sorted membership
in the manifest. Give the list to the repository's own harness, check the
exit code and compare sorted passing filenames with the planned list.
Both guest and coordinator match the whole title, allowing one optional
numeric Bun duration in milliseconds or seconds. Require a single zero
failure count and reject contradictory skips, failures or extra verification
summaries. The coordinator checks the guest's count against the plan.

## Consequences

One guest builds the compiler once for the selection. A worker needs a
workspace proof. Large selections share the job's one-hour timeout and
memory budget. Choose smaller shards when needed. This profile is
independent of the four focused standalone jobs and cannot use their
parallel placement. It provides no browser, mutation or full CI claim.

[Current design](../DESIGN.md#compiler-verification)
