# ADR 0003 — Build Grove as a standalone Rust platform

Accepted · Recorded 2026-12-12 · [Design revision 39fe189](https://github.com/rust-js-lang/grove/commit/39fe189)

## Context

A new mini should contribute to Rust.js without installing an agent stack or joining an existing inventory.

## Alternatives

Adapting the existing cluster tools would shorten the prototype phase but tie every new runner to their configuration.

## Decision

Own enrollment, planning, scheduling, execution and verification in Grove. Learn from other systems independently. Use standard Git, SSH, SQLite and OS services. Keep project correctness rules in Rust.js.

## Consequences

Grove must implement lifecycle and recovery itself. A clean mini can qualify independently, and deployment no longer tracks other internal tools.

Supersedes [ADR 0001](0001-reuse-the-existing-cluster-stack.md).

[Current design](../DESIGN.md#system-architecture)
