# Disposable execution

**Every attempt starts clean and ends with verified teardown.** Run the same
job on any compatible Mac with all persistence integrations disabled. It must
be able to build and test from its declared inputs alone. The next job must
be unable to observe the previous job's files, environment or processes.

This guarantee covers job-created state on the runner. The host keeps Grove,
its machine identity, a trusted read-only OS image and minimal recovery
metadata. Git history, authoritative input bundles and verification records
belong to separate coordinator services, even when a Mac hosts both roles.
Cleanup means discarding the execution environment. It makes no claim about
forensic erasure of storage media or undoing external network side effects.

## Layers and ownership

| Layer | Owns | Lifetime |
| --- | --- | --- |
| 0. Executor | Create an isolated machine, deliver inputs, run steps, stream results, destroy and verify | One attempt |
| 1. Workflow | Resolve source revision, OS image, tools and dependencies into an immutable plan | One plan per revision and policy |
| 2. Optional persistence | Restore and save named caches, publish and retrieve declared artifacts, connect remote build tools | Independent services and retention policies |

The [workflow planner](reuse.md) expands reusable definitions before dispatch.
Dependencies point down. The executor accepts a plan and bounded input and
output streams. It has no cache client, cache key logic, artifact retention
policy or knowledge of Rust.js. Run it with a local test harness supplying
the same bytes as the coordinator. Steps within a job can share writable
state. Each shard, retry and subsequent job gets a new environment.

### Example without persistence

For a Rust.js corpus check the workflow pins the Git tree, OS image and
toolchain bundle by digest. Resolve Rust components and targets from
`rust-toolchain.toml`, package contents from lockfiles and the Bun version
from project policy. Supply the actual inputs from authoritative sources
on 04 so an empty runner works with the internet disconnected. A missing
required input is a provisioning failure. A cache miss must never be one.

Inside the guest install tools, build the compiler, run the native and JS
versions of `adapter_drops.rs` and return their comparison and case receipt.
Discard the checkout, HOME, tools, package downloads, compiler, target
directory, browser data, credentials and temporary files together. Repeating
the same check on the same Mac starts from the original image.

## Execution boundary

Prototype a fresh macOS VM per attempt on Apple Silicon. Start from a
verified project-neutral image with a Grove guest helper. Give each attempt
private writable disks and VM state. Never update the template from a used
guest. Run all workflow setup and post-job hooks inside the guest. No
writable host mounts, host shell fallback, forwarded SSH agent, developer
keychain, host package installs or direct access to controller storage.
The host supervisor holds the runner identity. Scope guest access to the
declared streams and restrict network access by default.

A temporary directory and redirected HOME cannot contain a global install
or a detached process. Reject a backend that cannot meet the boundary.
Validate VM startup, resource use, supported OS versions, reboot behavior
and browser support on one mini before committing to fleet capacity.

## Completion protocol

1. **Reserve.** Journal the opaque attempt ID, lease generation and owned
   resource identifiers durably before allocation. Keep job contents and
   credentials out of the journal. A partial creation also needs teardown.
2. **Run.** Stream logs and a provisional outcome to the coordinator.
   Hold the slot through teardown. Bound execution and output collection
   separately. No step or user hook can waive cleanup.
3. **Destroy.** On success, failure, cancellation, timeout, lease loss or
   failed transfer, stop the guest, terminate helpers, invalidate attempt
   access, disconnect devices and remove all private disks, saved state,
   scratch files and staging buffers. Never save a guest snapshot for reuse.
4. **Verify.** Reconcile the journal with actual processes, devices, grants
   and storage. Require no remaining resources for the attempt. Persist
   this finding before sending a cleanup receipt keyed by runner, attempt
   and generation. Retrying delivery must be safe.
5. **Release.** Accept a pass only with the matching result and cleanup
   receipt for the current lease. A failed test stays failed. A missing
   result cannot become a pass. If cleanup fails, quarantine the runner,
   report the resource and retry teardown before admitting work. Preserve
   any known test failure separately from the infrastructure error.

After a crash or power loss, block admission until the supervisor reconciles
the journal and detects orphaned Grove resources. Retry destruction safely,
even if a resource was already removed. Never delete unrelated host data.
Unknown ownership requires inspection. The coordinator may reassign expired
work elsewhere. A late result cannot revive that lease. A recovery receipt
may clear quarantine independently of the old job's outcome.

## Optional persistence, after the baseline passes

| Mechanism | Contract | Failure behavior |
| --- | --- | --- |
| Dependency or build cache | Restore a verified copy into guest scratch. Scope keys by trust domain, project, OS, toolchain and relevant inputs. | Miss, outage or invalid content triggers a clean build. |
| Artifact | Export only declared paths to an external store with digest, access policy and expiry. Downstream jobs explicitly declare required inputs. | Missing required uploads or downloads fail the dependent operation. |
| Remote build cache | Configure a compatible build tool inside the guest through a workflow integration. | Fall back to local compilation for an unavailable optional cache. |

Default to no exports. The receipt and bounded diagnostic stream are part
of the execution protocol. No implicit archive of a workspace or HOME.
Validate paths and sizes, reject escaping links and exclude credentials.
Stage exports before destruction with a deadline. Commit a cache entry
only after successful verification and cleanup. Expire abandoned uploads.
Diagnostic artifacts may be retained on failure by explicit policy. Keep
all stores outside the executor and never mount a shared writable cache.
A fresh run must be possible with all optional cache reads and writes off.

## Acceptance tests before adding cache support

- With persistence providers absent, run the Rust.js proof twice on one
  mini and once on a second mini. Compare case membership and outcomes.
- In attempt A write unique markers to HOME, temp, checkout, global tool
  paths and shell startup files. Start a background process. Attempt B must
  see none of them. Inspect host processes, mounts and disk inventory too.
- Repeat for a failed test, cancellation, timeout, interrupted upload,
  killed supervisor, lease expiry, reboot and partial guest creation.
- Inject a teardown failure. Assert no green result, no new job on that
  runner and successful recovery after the fault clears. Test duplicate
  receipts, stale generations and an unrelated host directory.
- Measure VM boot, input transfer, execution, teardown, peak disk and
  memory separately. Check for accumulating resources across repeated jobs.
- For each later integration, compare disabled, empty, warm, unavailable
  and corrupted cache runs. Verify identical test verdicts and isolation.

## Comparison behind this decision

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
