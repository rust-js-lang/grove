# ADR 0005 — Make execution disposable and persistence optional

Accepted · Recorded 2026-12-12 · [Design revision f0893e1](https://github.com/rust-js-lang/grove/commit/f0893e1)

## Context

Warm clones, installed toolchains and mutable build directories can hide undeclared inputs. Deleting a workspace alone leaves other job changes behind.

## Decision

Give every attempt a clean environment. Verify teardown before accepting a pass. Quarantine uncertain runners. Introduce external caches and artifacts only after an uncached run succeeds.

## Consequences

Each job pays setup and teardown costs. Measure them independently. A fresh macOS VM is the initial prototype candidate. Its suitability remains unverified.

## Alternatives

[GitHub-hosted runners](https://docs.github.com/en/actions/concepts/runners/github-hosted-runners)
normally receive fresh VMs. [Persistent self-hosted runners](https://docs.github.com/en/actions/concepts/runners/self-hosted-runners)
can reuse state. [Ephemeral registration](https://docs.github.com/en/actions/reference/runners/self-hosted-runners#ephemeral-runners-for-autoscaling)
leaves wiping to operator automation. Grove keeps one machine registration
and disposes of each execution environment. GitHub's separate
[dependency caches](https://docs.github.com/en/actions/concepts/workflows-and-actions/dependency-caching)
and [workflow artifacts](https://docs.github.com/en/actions/concepts/workflows-and-actions/workflow-artifacts)
inform the two distinct persistence contracts above.

[Takt's macOS design](https://github.com/crmne/takt/blob/dd6c69e59c78f81dfb2004ab7c21de166eec8835/docs/_machines/windows-and-macos.md)
also uses fresh guests. Grove will implement its own lifecycle and require
evidence of cleanup before a verified pass. This is a design target.

[Current design](../DESIGN.md#disposable-execution)
