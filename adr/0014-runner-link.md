# ADR 0014 — Run one plan over a mutually authenticated connection

Accepted · 2026-12-12

## Context

[Attempt receipts](0011-attempt-receipts.md) let a coordinator delegate
execution. A second machine introduces failures that the local implementation
cannot model. A socket can close after launch, after teardown or before a
receipt reaches SQLite. A successful TCP write proves none of those events.

## Alternatives

A shared work directory gives two hosts access to mutable staging files.
SSH would require inbound remote login on every runner. A permanent agent
would add installation, restart policy, discovery and enrollment to the
first cross-process test. See [transport research](../docs/research/runner-transport.md).

## Decision

Offer an explicit, one-session link. The operator exchanges public DER
certificates through a trusted channel and selects one peer on each end.
The worker connects outbound. Both peers require TLS 1.3, the Grove
application protocol and an exact match to the pinned certificate. Each
Grove home retains its private key. Treat both operators as trusted with
the entire source revision, staged inputs, scripts and logs.

The coordinator keeps its normal database and exclusive slot. It sends
pinned boot and tool inputs once per session. The worker verifies those
inputs against its own binary and holds them in memory. Each job supplies
a lease, script, timeout and length- and digest-checked source and bundles.
The worker stages a local VM using the same disposal path as local jobs.
The coordinator receives provisional output and a final receipt. Only a
receipt matching the authenticated runner and current lease can finish work.

A worker journals the coordinator fingerprint with the lease. Loss of
contact during execution triggers cancellation. If the coordinator lacks a
cleanup receipt, record an unresolved attempt. Reconcile with that worker
before assigning it another plan. A recovery-only connection needs neither
the source nor the staged inputs. Unknown ownership blocks cleanup.

## Consequences

Both processes must remain available until completion. A network failure
can require an explicit reconnect even if the worker has already cleaned
up. Reconnect with the same identities. Losing a key can require manual
investigation. No automatic retry, background service, host registry or
remote qualification is implied. [Enrollment](0004-two-enrollment-paths.md)
remains a separate milestone. Test the transport with isolated homes,
a mismatched pin, interrupted input delivery, cancellation, death of
either process, recovery and fresh guest runs on loopback. Physical network,
sleep and reboot behavior still need hardware validation.

[Current design](../DESIGN.md)
