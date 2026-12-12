# ADR 0001 — Reuse the existing cluster stack

Superseded · Recorded 2026-12-12 · [Design revision 3e59131](https://github.com/rust-js-lang/grove/commit/3e59131)

## Context

The original plan aimed to distribute Rust.js checks quickly using services already present on the minis.

## Alternatives

Building independent services would give Grove control over enrollment and scheduling at the cost of a longer initial rollout.

## Decision

Use fofa for setup, Agent Hub for leases and Forge for execution and receipts.

## Consequences

This reduced initial development but made Grove depend on the existing fleet inventory, agent configuration and release cycles. The standalone design replaced this approach before implementation.

Superseded by [ADR 0003](0003-standalone-grove.md).

[Current design](../DESIGN.md#system-architecture)
