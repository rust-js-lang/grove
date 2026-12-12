# Remote runner transport

The first transport test should use two private Grove homes, two processes
and a real guest on one Mac. It must produce the same plan and evidence
as a local attempt. A laptop test cannot verify mini onboarding, reboot,
network permissions or service availability with the MacBook asleep.

## Options

An SSH subprocess is convenient on managed Macs. It requires inbound
access and a persistent SSH relationship if used for every job.
[ADR 0004](../../adr/0004-two-enrollment-paths.md) includes a fresh Mac
without Remote Login. Use SSH only for authenticated bootstrap on
managed machines. A shared directory introduces another owner of attempt
files and makes crash recovery across machines harder to prove.

Use outbound TLS from each runner. [Rustls](https://docs.rs/rustls/latest/rustls/)
supports both ends of this connection in the Rust executable.
[rcgen](https://docs.rs/rcgen/latest/rcgen/) can generate local keys and
certificate requests. Keep the cluster trust root separate from public
web roots. Match each authenticated peer to an enrolled public key.
Check revocation and lease ownership before accepting results.

## Failure tests

- Start an unregistered worker with the same display name. Reject the
  connection before sending source.
- Interrupt input delivery. Verify the worker has no VM, journal or
  partial files. Reconnect and deliver a fresh lease.
- Interrupt the coordinator during execution. The worker must stop its
  guest, verify teardown and reconcile the abandoned lease on reconnect.
  Block admission on uncertain ownership.
- Interrupt the runner after the guest exits and before acknowledgment.
  A late result must never satisfy a reassigned job.
- Repeat after a provisioning failure and during coordinator cancellation.
  Check locks, scratch, process groups and the next isolation probe.
