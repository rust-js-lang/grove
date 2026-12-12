# ADR 0020 — Replay a full local commit without switching branches

Accepted · 2026-12-13

## Context

A developer should be able to reproduce a failed run while continuing
work on the current branch. [Local experiments](../docs/research/commit-replay.md)
also showed that replacement objects can change bytes under a recorded ID.

## Alternatives

Checking out a detached commit disturbs the working copy. Accepting branch
names or abbreviations makes the selected revision depend on later refs
and objects. Fetching missing data on demand adds network and credentials
to snapshot resolution.

## Decision

Accept an optional full commit ID on inspect, stage, plan and run. Resolve
it once per command and require an exact match to the canonical commit.
Use HEAD by default. Disable replace objects and lazy fetch throughout
the shared Git helper. Read the selected archive for the workflow, case
membership and dependency recipes. Pass its revision to Git packing,
history and the guest's shallow checkout where applicable. Anchor archive
traversal at the root of the discovered Git repository even from a
subdirectory. Initialize guest Git with the object format corresponding
to the full ID length before unpacking.

## Consequences

Use only trusted local commits. Fetch missing objects separately. Existing
named worker capability checks still compare the selected inputs with
the worker's proof. Replaying a run does not recreate a past Grove binary,
change enrollment or alter the checkout. Historical replay provides
one input for [shadow comparisons](../DESIGN.md#proposed-operator-experience).
