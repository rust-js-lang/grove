# ADR 0015 — Bind named runner eligibility to a disposable compiler proof

Accepted · 2026-12-13

## Context

The [one-session link](0014-runner-link.md) authenticates both ends. Before
assigning a compiler job by name, the operator also needs evidence that
the selected key delivered a correct result and the VM was destroyed.
[Runner onboarding research](../docs/research/runner-onboarding.md) separates
registration, qualification and availability.

## Alternatives

A successful handshake says nothing about virtualization or suite behavior.
Accepting the latest successful run from history could reuse an old receipt
or credit another machine. A permanent daemon and automatic installer would
make qualification harder to exercise in isolation on one Mac.

## Decision

Start with pinned certificates and foreground connections. Bind each name
and worker certificate to one another in a private coordinator database.
A qualification request clears previous eligibility and records the most
recent run ID before connecting. Every qualification starts with the embedded
Rust.js compiler profile. It compiles a trusted revision and compares
native Rust and generated JavaScript on test/corpus/adapter_drops.rs.

Require a newer successful run with one clean compiler receipt, the pinned
worker fingerprint, a unique case marker, digests for both compiler outputs
and matching nonempty output digests. Store the run ID, executable digest,
output digest and an environment fingerprint covering the executable and
the actual Cargo bundle. The executable contains guest scripts, protocol,
tool pins and the qualifying plan. Updating Grove requires requalification.
A different Cargo bundle also requires a fresh compiler proof. The focused
Bun profile requires the same qualified build and uses no Cargo inputs.

Workspace qualification adds the combined check in a second guest over the
same authenticated connection. Require the same revision and worker, a
newer run and verified cleanup before promoting both together. Bind the
modules digest to the workspace proof. Typechecks require the tested modules
and build. The combined check requires both bundles.

Retire names permanently within that Grove home. Refuse retirement during
an unresolved attempt. Keep public identity and history so an old certificate
cannot bypass retirement through a direct one-session assignment.

## Consequences

This is an explicit trust relationship between operators. A trusted worker
can misreport results. The credential identifies a key, and moving that key
can move the identity. No hardware attestation is supplied. Keep private
keys on their original hosts. A failed qualification leaves a name reserved
and unavailable until the same peer qualifies. Repeating qualification
always runs a fresh guest. Other capabilities, launchd supervision, automatic
installation, key rotation and fleet scheduling remain separate decisions.

[Current design](../DESIGN.md#runner-enrollment)
