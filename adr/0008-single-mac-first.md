# ADR 0008 — Start on one Mac and add capacity by joining runners

Accepted · Recorded 2026-12-12

## Context

Someone with one Mac should get a real Rust.js verdict before deciding
whether a second machine is worthwhile. The ten-Mac deployment is one
example. No project should depend on its hostnames or size.

## Alternatives

Requiring a dedicated coordinator adds hardware and enrollment work to
the first run. A separate local executor would be simpler initially but
could hide scheduling, isolation and cleanup bugs until a second Mac joins.

## Decision

Start the coordinator and one local runner together by default. Use the
same plans, leases, disposable environments and verification for local and
remote jobs. Enroll additional Macs through [ADR 0004](0004-two-enrollment-paths.md).
Adding a runner changes available capacity without changing repository
configuration, workflow definitions, Git remotes or ownership of the coordinator.

## Consequences

The first real execution test requires only one supported Mac. Work may
queue behind a single slot. A sleeping sole coordinator pauses scheduling.
An always-on coordinator remains an explicit deployment choice. Verify
both expansion and return to one machine with the same project.

[Current design](../DESIGN.md#one-mac-first)
