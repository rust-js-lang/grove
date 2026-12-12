# ADR 0016 — Pair a foreground worker with a one-use invitation

Accepted · 2026-12-13

## Context

[Named qualification](0015-compiler-qualification.md) requires two
installed executables and an authenticated exchange of public certificates.
A fresh Mac may have neither Grove nor Remote Login enabled.

## Alternatives

Keep the manual path for managed installations. SSH requires an existing
trust relationship. A hosted installer adds a release service and requires
a second check that its build matches the coordinator. A reusable bearer
token in shell history could admit a different worker.

## Decision

Use a [pinned download and session confirmation](../docs/research/runner-pairing.md).
The foreground coordinator serves its signed executable once, accepts one
bounded certificate proposal, and requires a code from that mutual TLS
session. No repository bytes are served by the download endpoint.

Confirmation reserves the name and invalidates its previous proof before
approval is sent. Prior to confirmation the candidate has no authority over
a registered key. Explicit certificate qualification still invalidates the
grant before preparing source. The worker persists its key and controller
pin, installs the verified build by digest and removes its download before
taking assignments. Require the usual compiler and optional workspace
receipts over the approved connection. Reconnect by name for recovery.

## Consequences

The worker retains its identity and signed executable across runs. Both
processes stay in the foreground. A lost connection after confirmation
can leave a reserved name without an installed key. Never silently bind
that name to a different key. The invitation can be consumed by an
unrelated connection, so use a trusted private network. A hard kill of
the bootstrap shell before installation can leave a private download.
Existing manual keys cannot be adopted. A lost final receipt may leave
only the old controller aware of the obligation to reconcile. Require
a fresh identity or a matching stored controller. Hold the existing slot
through confirmation and check again under the slot before committing.
A rolled-back database with no schema permits a new attempt.
No boot service, automatic scheduling or remote shell access is introduced.

Verify with tests/pair.py, tests/qualification.py and tests/link.py,
including rejection, interrupted installation, recovery and fresh work.

[Current design](../DESIGN.md#runner-enrollment)
