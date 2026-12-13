# ADR 0027 — Schedule host checks with CPU and RAM reservations

Accepted · 2026-12-13

## Context

Grove's local verification graph mixes small shell and Python checks,
parallel Cargo builds and guest suites. Counting commands alone hides
their different costs. The development Mac has 14 cores and 36 GiB.

## Decision

Use the optional Forge version 2 project interface with at most four
commands, twelve CPU slots and 24 GiB of reservations. Give the host
Cargo commands up to ten jobs, leaving room for independent checks.
Keep exclusive resources for the Cargo directory, signed binary and VM
tests. Keep the standalone Cargo and CI commands independent of Forge.

## Alternatives and consequences

Raising the job count alone would allow overlap without budgeting
parallel builds. Serializing all commands would delay small checks.
Estimates need maintenance and older Forge versions reject the manifest.
Resource decisions appear in local receipts. A second invocation in a
different checkout has its own budget. Only Grove's existing locks govern
guest access, including on interruption and recovery.

[Design](../DESIGN.md#product-vision)
