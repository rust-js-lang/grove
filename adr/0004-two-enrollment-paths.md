# ADR 0004 — Support local and remote runner enrollment

Accepted · Recorded 2026-12-12 · [Design revision 4ee0983](https://github.com/rust-js-lang/grove/commit/4ee0983)

## Context

GitHub Actions makes adding a fresh Mac straightforward. SSH is convenient on a managed Mac but adds work to a fresh one.

## Alternatives

SSH alone requires preparing each Mac. Local pairing alone requires visiting machines that already trust the controller.

## Decision

Offer a generated local command with pairing confirmation and a remote join over trusted SSH. Both paths enter the same enrollment and qualification protocol.

## Consequences

Two entry points require tests. Both must prove that the named machine ran a real Rust.js check. Measure operator time separately from registration and qualification.

See the [runner onboarding comparison](../docs/research/runner-onboarding.md).

[Current design](../DESIGN.md#runner-enrollment)
