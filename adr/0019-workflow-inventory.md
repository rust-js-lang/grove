# ADR 0019 — Inspect committed GitHub Actions definitions before shadow runs

Accepted · 2026-12-13

## Context

Rust.js distributes checks across workflows, reusable calls and composite
actions. A passing local profile cannot establish equivalence to those jobs.
The [inventory research](../docs/research/workflow-inventory.md) identified
nested steps and dynamic matrices in the current project.

## Alternatives

Scanning a checkout would mix committed jobs with edits. An archive can
omit files. Running a planner from the project would execute scripts and
require runtime dependencies before inspection.

## Decision

Read workflow and action blobs at one Git commit with lazy fetch and
replacement objects disabled. Emit JSON with a row for each source job
and references to related definitions. Keep event, matrix and conditional
expressions unevaluated. Give advisory Rust.js migration guidance by file
and job ID. Keep this path separate from runner initialization and execution.
Reject possible YAML aliases before parsing. Budget repeated metadata
before copying it into job rows and finish bounded serialization before
writing to stdout. Reap Git children on interruption and restore normal
signal handling before parsing so a blocked consumer cannot prevent exit.

## Consequences

Inspection can run without a Grove home, a runner or GitHub credentials.
It requires local Git objects and a Git supporting --no-lazy-fetch. The
inventory cannot qualify a job or substitute for a [comparison of actual
runs](../DESIGN.md#proposed-operator-experience). Keep the report private
because it can include literal values from committed workflow configuration.
