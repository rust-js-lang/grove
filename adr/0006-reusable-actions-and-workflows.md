# ADR 0006 — Separate step reuse from workflow reuse

Accepted · Recorded 2026-12-12 · [Design revision b4f029d](https://github.com/rust-js-lang/grove/commit/b4f029d)

## Context

Rust.js needs common setup in several jobs and the same checks on manual and push events.

## Decision

Expand actions inside the caller’s job. Expand workflow calls into named job graphs with typed inputs, explicit outputs and independent cleanup. Start with local definitions.

## Consequences

The planner must detect cycles and validate interfaces. Shared definitions preserve job isolation. GitHub examples require translation into Grove syntax.

## Alternatives

[GitHub Actions](https://docs.github.com/en/actions/concepts/workflows-and-actions/reusing-workflow-configurations)
distinguishes composite actions from reusable job graphs. Its
[workflow calls](https://docs.github.com/en/actions/how-tos/reuse-automations/reuse-workflows)
provide named inputs, outputs and secret passing. Grove keeps the familiar
`uses`, `with` and `needs` layout. It starts with a smaller independent
schema, typed action inputs, visible nested steps and explicit cleanup
gates. Existing GitHub YAML requires translation. Marketplace actions,
matrices and secret forwarding are outside the first version.

[Current design](../DESIGN.md#reusable-actions-and-workflows)
