# Rust.js on ten Macs

## The development loop

1. Keep editing locally. Use the existing Forge watcher for a single corpus
   case or a focused Bun test. Uncommitted experiments stay local. A focused
   pass answers only the question asked.
2. In a migrated checkout, `origin` is the private Grove Rust.js repository.
   Keep `bun run push --limit=<seconds>` as the sole landing command. Keep
   Rust.js's machine turn, rebase, numbering, push guard, regeneration,
   selection, mutation and React gates. If main moves, its existing retry
   rules apply. No new PR or long-lived feature branch is required.
3. Git accepts a fast-forward to main. Report **landed** immediately with
   the commit and a persistent run ID. The current checkout can disconnect.
   A post-receive hook wakes the coordinator. A reconciler walks first-parent
   history from the last processed tip after crashes. If push boundaries
   were lost, check every missing commit. Never silently skip one.
4. Grove runs a full check for each landed tip, even if another tip arrives.
   Stream the first failing case, expected and actual output, machine,
   toolchain, revision and a local reproduction command. A failed required
   check marks main red and gets repair priority. A fix is a new commit.
5. Distinguish **landed**, **verified**, and **published** in status. A
   verified tip has complete evidence for its exact revision and policy.
   A later failing tip cannot replace it. Publication is a separate decision.

## Placement

| Host | Responsibility | If unavailable |
| --- | --- | --- |
| MacBook 05 | Daily workspace, CLI, approval, opt-in spare compute on AC | The minis keep checking and recording results. No automatic approval. |
| Mini 04 | Existing hub and shared cache host. Add bare Git, Grove coordinator, metadata and isolated publisher. Advertise spare runner capacity only when healthy. | Local commits continue. Pause writes and publication until recovery. |
| Minis 01–03, 06–09 | Seven general runners for compiler checks, browsers, corpus and mutations | Reassign expired work to a compatible host. |
| Mini 10 | General runner plus a separately stored recovery copy | Alert on backup lag and pause publication if recovery is unverified. |

Use the existing fleet inventory and fofa roles for installation, launchd
for services and the private fleet network for transport. Determine actual
CPU, disk, memory, toolchains, browser versions and availability by heartbeat.
Start with one heavy job per host under the existing turn mechanism. Never
wait for all ten. Reserve capacity on 04 for Git and the hub. Drain 10 during
backup if needed. The laptop currently hosts an Artifactory proxy role.
Prewarm pinned dependencies on the minis and test cold starts without 05.
Where a proxy is required, provide a mini-hosted endpoint before cutover.

## Minimal implementation

Build a Rust CLI and a single coordinator process. Use stock bare Git over
restricted SSH for objects, refs and transfer. Keep one SQLite database in
WAL mode on local disk for run metadata and a checksummed file store for
logs and reports. No distributed database or custom Git protocol is needed.
The authoritative sources are Git for code, Grove for verification and
publication, and the existing pool for job leases.

| Record | Identity and important fields |
| --- | --- |
| Repository | Stable ID, allowed SSH identities, main ref, configured public destination |
| Run | Repository, old and new object IDs, trusted policy digest, toolchain manifest, check plan, state |
| Task | Run, job kind, shard, exact case membership, resource requirements, pool ID |
| Attempt | Task, lease generation, worker, timings, exit state, report digest |
| Publication | Destination, previous public ID, candidate, evidence digest, approver, timestamps, observed remote ID |

Use unique dispatch keys per run and shard. Persist intent before enqueue,
then reconcile against the pool after restart. Count only a successful result
for the current lease generation. Expired workers cannot overwrite newer
results. Retry infrastructure failures twice with backoff. Preserve failed
test evidence and require explicit investigation of flakes. A missing report,
timeout or lost worker never counts as green.

### Integrate with the existing tools

- **Rust.js owns correctness.** Keep the plan aligned with `scripts/push.ts`,
  `scripts/select.ts`, `test/ci.test.ts` and `.github/workflows/check.yml`.
  Move the test-map producer and lookup into the cluster before switching
  origin. A missing, stale or incompatible map selects all. Preserve the
  existing explicit exceptions for local checks. They never waive the full
  verification gate. Adapt CI status reporting to find Grove runs by SHA.
- **Forge owns existing execution and receipts.** Its fleet mode currently
  expects a public-origin revision. Add a trusted Grove source option and
  reuse its case planner and receipt checks. Fetch the pinned SHA from the
  local bare repository. Use pool workers instead of nesting Forge SSH
  fan-out inside each task. Verify disjoint assignments and exact coverage,
  distinguishing repeated controls from actual cases.
- **The cluster owns capacity.** Extend the agent-hub pool with typed Rust.js
  job kinds and a trusted runner adapter. Do not assume the current
  integration/specs jobs accept Rust.js. Submit a revision and plan ID,
  never arbitrary shell strings. Respect existing pool priorities. Give
  interactive failures short queues and age background jobs to avoid starvation.
- **Grove owns the result.** Record a versioned mapping of every required
  workflow job to an equivalent cluster check. Include formatting, Clippy,
  Cargo, generated std, Bun, browser, Vite, native-vs-JS corpus, mutations,
  React and Wasm where required. Check counts, skips and outputs in shadow
  runs. Ubuntu-specific checks need a validated local Linux VM image on a
  mini or remain explicitly blocked. Verify architecture-sensitive behavior
  before claiming parity. Never equate a macOS pass with Linux coverage.

### Execution and caching

Maintain a warm read-only Git mirror per runner and a disposable worktree per
attempt. Pin the revision before execution. Keep source, generated outputs
and mutable Cargo targets isolated. Use local incremental targets only under
exclusive ownership with matching inputs. Start with dependency reuse via
sccache where available. Build once per compatible host for a batch and
reuse only when the compiler digest and dynamic library paths are verified.
Do not copy a raw target directory between machines.

Use measured case times to balance independent shards. Avoid distributing a
small test when setup costs more than the check. Cache keys include repository,
source inputs, lockfiles, compiler and runtime versions, OS/architecture,
flags, relevant environment, runner image and check definition. Never accept
a cache hit as a test receipt. Permit a clean rerun with caches disabled.

### Trust and recovery

Run trusted local work only. Keep Git storage, worker accounts and publication
credentials separate. Workers can read the assigned repository and return
results but cannot write main or publish. Never run unreviewed public PR code
on these Macs. Restrict access to logs and redact environment secrets.

Replicate refs and objects from 04 to 10 after accepted pushes. Take a
consistent SQLite backup and copy immutable evidence with a manifest of refs
and hashes. Keep independent daily snapshots so deletion cannot propagate
through every copy. Target under five minutes of replication lag, alert on
misses and show the last recoverable SHA. Weekly public sync cannot recover
a week's private work.

On primary loss, fence 04 before promoting another mini. Restore into an
isolated directory, run Git and SQLite integrity checks, reconcile against
developer clones and the public tip, and rerun checks with missing evidence.
Resume with one writer only. Test restore before cutover and monthly thereafter.
A cluster-wide loss remains a risk with exclusively on-site backups.

## Delivery order

1. **Measure and shadow.** Replay the same Rust.js revisions from a read-only
   clone on one, three and nine minis. Compare warm and cold p50/p95 time to
   first failure and full verdict, queue delay, cache reuse and missing cases.
   Include a known failing revision, a compiler edit and a small test edit.
2. **Prove independence.** Run with the laptop asleep and GitHub disconnected,
   kill a worker mid-shard, restart the coordinator, restore a backup and
   compare complete receipts against established CI. Block cutover on any
   unexplained discrepancy. Benchmark against today's Forge workflow.
3. **Switch one repository.** Follow the [cutover checklist](publication.md).
   Rehearse two weekly cycles against a disposable destination. Review the
   first real batch manually.
4. **Expand only after measurements.** Add another repository through its own
   check policy and storage namespace. Consider custom Git serving only if
   clone or push timings dominate measured developer wait time.
