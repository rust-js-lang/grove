# Dispatching independent Rust.js jobs

The existing focused profile establishes a baseline with one Bun process.
Its four files need neither workspace dependencies nor compiler output.
They provide a small test of parallel placement on isolated machines.
Compare sorted file and case names against that baseline and compare the
sharded plan digest between serial and parallel executions. Additional
guest boots and source transfers cost time. Measure overlap separately
from elapsed time and make no speed claim from a loopback test.

## Coordination

[SQLite WAL](https://www.sqlite.org/wal.html#concurrency) allows concurrent
readers and a single writer. Keep the existing database on the coordinator.
Commit a batch of distinct leases before dispatch. This leaves a complete
set to reconcile even if the controller disappears during upload.

[Rust scoped threads](https://doc.rust-lang.org/std/thread/fn.scope.html)
can borrow the immutable source snapshot and join before the scope ends.
Each thread controls a separate runner. Sharing one runner would conflict
with its exclusive guest lease. A mutex protects each remote stream.
One replaceable log snapshot per worker bounds pending console data.
The controller polls cancellation and records progress without waiting
for the database writer. Durable receipts are processed after all active
guests have returned, including clean results from siblings of a lost worker.

## Alternatives

One scheduler process per runner would require cross-process coordination
of selection, cancellation and completion. A persistent queue also needs
heartbeat and retry rules after sleep. Bounded batches let the foreground
coordinator use the current single-session protocol. A slow guest delays
the next batch and the coordinator has to stay awake. This trial only
places independent standalone jobs. Dependency scheduling and persistent
agents remain separate decisions.
