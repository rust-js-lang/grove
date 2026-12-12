# ADR 0024 — Divide a corpus selection among workspace runners

Accepted · 2026-12-13

## Context

The [complete comparison](0022-corpus-controls.md) runs in one guest.
A developer with several Macs can distribute independent cases. The
[standalone pool](0017-parallel-standalone.md) already records separate
leases and receipts. Its short jobs can share sessions across batches.
A corpus job may occupy its guest for an hour.

## Alternatives

Independent invocations of `--shard` require an external record of the
revision, coverage and controls. Reusing a fast worker for extra jobs
would complicate placement and leave idle sessions waiting for the
longest comparison. Running several large guests under separate homes
on one laptop risks exhausting memory.

## Decision

Use [Rust.js partition rules](../docs/research/corpus-pool.md) to deal a
sorted selection into two to four nonempty jobs. Record the names on
each node. Give requested controls to the first job only. With `--all`
each guest independently discovers its numbered shard. For subsets send
the final list to each guest. Verify each receipt against its own node.

Run serially by default. A pool uses one batch with one owner per job.
Check workspace grants against the build, Cargo environment and JS bundle.
Send the same archive, Git pack and staged bundles to each participant.
Release each remote worker after its receipt. Preserve the existing
recovery requirement for every missing receipt.

Each large helper holds a common advisory lock for its macOS account
through VM shutdown. The home guest lock still protects scratch. Check
parent liveness during the wait and charge it to the job deadline.

## Consequences

Every part pays full build and input costs. Plan one large guest per
physical Mac. Different accounts on one host are outside this limit.
The empty lock file persists between runs so contenders share an inode.
Loopback can prove placement and cleanup but cannot measure fleet speed.
