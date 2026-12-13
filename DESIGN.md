# Grove design

This is the current design for Grove. [Architecture decision records](adr/README.md)
explain how it evolved. Update this file when the design changes.

**Status** — [M1 validated on one Apple Silicon Mac](docs/m1.md).
Foreground runner groups are available for the focused standalone files.
Persistent scheduling, Git hosting and production publishing remain design targets.

Grove should shorten the time from editing Rust.js to finding a wrong answer.
With an always-on coordinator, a developer can land a change from the MacBook, close the lid and return to
a reproducible verdict from the minis. Rust.js keeps its own Git history.
GitHub receives approved snapshots after verification. A developer should
be able to try Grove on an existing GitHub project without rewriting its CI
or changing where they push.

## Product vision

**Grove is a self-hosted replacement for GitHub. Forge is an independent
build tool.** A team should be able to host a project, review changes,
run CI and publish releases entirely in Grove. Teams can adopt Grove CI
first while keeping their repository on GitHub.

Grove's platform roadmap includes Git hosting, access control, a web
interface for browsing code and history, pull requests, reviews, merge
policies, issues, project tracking, CI/CD, artifacts and releases.
GitHub migration and optional public mirroring support teams that use
both platforms. The [delivery order](#delivery-order) starts with
execution and verification for Rust.js.

Forge accelerates builds and tests. Developers can use it locally,
in GitHub Actions, in Grove workflows or with another CI provider.
Neither product requires the other. See [ADR 0026](adr/0026-grove-and-forge.md).

For Grove development, Forge runs the repository's [local build graph](forge.json).
Grove owns the signed CLI, staged input checks, loopback integration tests
and guest teardown. Host task logs and guest execution receipts have separate
scopes. The hosted workflow runs Cargo directly and checks for command drift.
The [host budget](adr/0027-host-budget.md) limits which tasks Forge admits
together. Grove still owns every guest slot and cleanup decision.

## M1 implementation

The local [coordinator](adr/0010-local-coordination.md) activates on demand.
`grove dev` initializes state, stages checksum-pinned guest inputs and qualifies
one runner. `grove plan NAME` and `grove run NAME` use a Git archive of HEAD
by default. [Commit replay](adr/0020-commit-replay.md) selects a full
local commit ID for inspection, staging, planning and execution.
Grove ignores Git replacements and disables lazy fetching during
snapshot reads. Archives start at the repository root. Shallow guest Git
uses the selected repository's SHA-1 or SHA-256 object format. The
working tree stays on the developer's branch.
The built-in `rust-js` profile resolves Bun from the project's packageManager
field and runs standalone runtime and architecture tests with an empty
guest Bun configuration. It excludes the compiler-building preload and does
not prove compiler or full CI parity. The original project stays untouched.

Local jobs target [linux, arm64]. The planner accepts repository-local calls,
composite steps, scalar inputs, named outputs, direct dependencies, shell
steps and pinned Bun and Rust recipes. Definitions run manually. Job timeout defaults
to 120 seconds. Each retry requires a new run. Results and teardown state
are stored in SQLite with the [expanded plan and lease receipts](adr/0011-attempt-receipts.md).
The coordinator selects a compatible runner through the in-process Runner
interface. Only the local implementation knows the VM staging path. Each
assignment carries its lease ID, source bytes, guest script, tool selection
and timeout. Reconciliation clears attempts only for the reporting runner.
The CLI defaults to one local runner. An optional
[one-session link](adr/0014-runner-link.md) selects a worker by certificate
fingerprint. The worker connects to the coordinator over mutually authenticated
TLS, verifies inputs in memory and runs the same local VM implementation.
Each process holds an exclusive slot in its own home.
The [standalone parallel profile](adr/0017-parallel-standalone.md) admits
two to four explicitly selected slots. The coordinator commits a batch
of independent leases before dispatch. It retains verified sibling results
and waits for each missing owner to reconcile. The same four jobs can run
sequentially in one slot. An unresolved remote
lease needs that worker's authenticated cleanup acknowledgment. Git
snapshot commands in run and stage inherit the lock, so a surviving Git
child delays admission after supervisor loss. The timeout includes image
preparation. The runner checks for cancellation and timeout between inputs
and again before launching a VM. Tests use
additional in-process implementations to check placement and stale receipts.

`grove status ID` inspects a run and `grove cancel ID`
requests cancellation. The sections below include future capabilities such
as other toolchains, managed runner pools, scheduling, automatic triggers, GitHub
translation and publication. The macOS/Rust examples describe those targets.

### Hosted integration

The [public GitHub workflow](adr/0025-hosted-verification.md) runs a
fixed Rust.js fixture directly on hosted Linux ARM64. The Mac verifier
independently derives four partitions from the pinned archive and checks
each transcript. Hosted checks issue no Grove leases or qualifications.
Real VM and link tests remain on trusted Apple hardware.

### Compiler verification

The [corpus profile](adr/0018-corpus-selection.md) resolves named cases
or one sorted shard against the captured Git archive. Each selection
builds Rust.js in a workspace guest. The manifest includes every selected
name. Compare the sorted list of passing cases with the manifest selection.
A workspace-qualified worker may run the same plan over the link.
The [control mode](adr/0022-corpus-controls.md) includes reviewed harness
tests in a separate manifest field. The coordinator verifies the union
of case names and control titles against one unfiltered file receipt.
Use `--all` for the complete corpus or append `--with-controls` to a
selection. Repeated controls do not increase case coverage.

[Partitioned corpus plans](adr/0024-corpus-pool.md) deal the sorted
selection across two to four nodes. Only the first receives controls.
A pool assigns one workspace-qualified owner per node for a single
batch. Each receipt must account for its own titles. A worker exits
after returning its receipt. Serial placement uses the same nodes.
Large VM helpers across homes under one macOS account share an exclusive
lock. Waiting for it consumes the job timeout and remains cancellable.

Native comparisons in the corpus and compiler proof use an
[ARM64 GNU Linux target](adr/0023-gnu-native.md). Each Rust guest verifies
the loader and libraries before use. Explicit WASI targets pass through.
The compiler and JavaScript tooling continue to run on Alpine.

The [compiler profile](profiles/rust-js/.grove/workflows/compiler.yml)
uses [offline tool and source provisioning](adr/0012-offline-compiler.md).
Run `grove stage rust-js-compiler` at a trusted revision before
`grove run rust-js-compiler`. A Rust tools step requires the pinned
rust-toolchain.toml and a staged Cargo.lock. Setup installs the selected
components into guest RAM. Cargo builds the workspace with the repository
configuration. Run adapter_drops.rs natively and compile it to JavaScript
using the newly built binary. Resolve @rust-js/std from the same snapshot.
Remove prior output and require a new nonempty regular JavaScript file.
Require successful exits, nonempty stdout and byte-matching output streams.
Provisioning journals a private directory and process group before staging.
On SIGINT or SIGTERM the supervisor reaps its active child and checks
group membership before cleaning up. After a crash, recovery waits for
the group to disappear before reclaiming that directory.
Unmarked staging directories require inspection.
The proof covers Bun and this Linux target. Node, bundled production JS and
the complete project corpus remain additional gates.

### Workspace verification

[Targeted Bun files](adr/0021-targeted-bun.md) share the pinned workspace
build with the combined and corpus checks. Each requested test file has
a separate Bun invocation in the same guest. The coordinator verifies
per-file counts and the selected paths against the manifest. Rust staging
also resolves the standalone serde workspace when present.

The [workspace input design](adr/0013-workspace-inputs.md) supports
`rust-js-types` for the project typecheck and `rust-js-check` for a
combined compiler and workspace check. A JavaScript tools step follows
Bun setup, resolves the installed dependency tree from the coordinator
and supplies pinned Node 26. The combined job runs Git-dependent checks
against a one-commit snapshot, with no remotes. A job can share build
products between steps. Each new run installs everything afresh.
Status includes provisional console output during execution. A busy history
writer can cause a provisional update to be skipped. The runner reaps the
VM and cleans its files before waiting to save the receipt. Only the
terminal result and verified teardown can establish a pass.

## Contents

- [Product vision](#product-vision) and [ownership](#ownership)
- [One Mac first](#one-mac-first)
- [System architecture](#system-architecture) and [placement](#placement)
- [Development loop](#the-development-loop)
- [Runner enrollment](#runner-enrollment)
- [Reusable actions and workflows](#reusable-actions-and-workflows)
- [Scheduling and verification](#scheduling-and-verification)
- [Disposable execution](#disposable-execution) and [cleanup](#completion-protocol)
- [Trust and recovery](#trust-and-recovery)
- [Migration from GitHub Actions](#migration-from-github-actions)
- [GitHub publication](#github-publication)
- [Delivery order](#delivery-order)

## One Mac first

[ADR 0008](adr/0008-single-mac-first.md) makes one supported Mac a complete
deployment. These commands describe the intended experience.

1. **Start locally.** Run `grove dev` in a trusted project. Start or reconnect
   to a persistent local coordinator and register one local runner automatically.
   Bind to loopback by default. Show any required OS consent, image download
   and tool preparation separately. No SSH setup, other machine, public
   repository, Git remote change or external cache is required.
2. **Run a check.** Use `grove run check` for a supported workflow named
   check. Snapshot the selected commit without modifying the working tree.
   Run eligible jobs sequentially when only one slot is available. Explain
   missing capabilities instead of silently changing the target platform.
   Keep history across restarts. Local jobs follow the same lease, isolation,
   result and cleanup rules as remote jobs.
3. **Add capacity.** Use [runner enrollment](#runner-enrollment). The first
   join offers to enable a reachable, authenticated private endpoint. Show
   the address and request any required firewall consent. Keep administration
   local by default. Verify the new Mac before scheduling work there. No
   inventory edits, workflow changes, data migration or coordinator move.
4. **Return to one Mac.** Drain or disconnect the additional runner. Retry
   expired work on a qualified runner in a fresh guest. Keep completed
   results. Report any jobs that require a capability no remaining Mac has.

Adding a runner does not make the coordinator highly available. When the
only coordinator sleeps, dispatch pauses. Reconcile attempts on wake.
For unattended builds with the laptop closed, place the coordinator on an
always-on mini. The numbered hosts, replication target and publication
schedule below describe our cluster deployment. A single Mac can verify
code without a replica. Backups and public publishing are separate choices.

### Acceptance test

Run a pinned Rust.js case twice with caches disabled and no network after
staging required inputs. Restart Grove and confirm one runner identity,
preserved results and clean guests. Join another Mac, run two independent
eligible jobs concurrently, then remove that Mac and repeat locally. Compare
case membership and verdicts throughout. Verify the checkout, remote URLs
and workflow files never changed. Measure hands-on time for the second join.

## System architecture

A single Rust binary provides the CLI, coordinator and runner. The coordinator
plans work and records results. Each runner manages a disposable environment
per attempt. Only the publisher can update public main.

```mermaid
flowchart TB
    L["MacBook · worker-05<br/>editor, CLI, optional runner"]
    A["Trusted agents on minis"]
    G["worker-04 · Grove<br/>Git over SSH · run tracking · local CLI/API"]
    Q["Grove scheduler on 04<br/>typed Rust.js jobs"]
    W["Nine minis · 01–04 and 06–10<br/>disposable job environments"]
    B["worker-10 · recovery copy"]
    P["04 · separate publisher<br/>weekly review and approval"]
    H["GitHub · public rust-js/main"]
    L -->|bun run push| G
    A --> G
    G --> Q
    W -->|claim| Q
    W -->|receipts and logs| G
    G -->|replicate| B
    G -->|verified commit| P
    P -->|fast forward| H
```

### Ownership

Grove schedules **jobs across runners**. A project's build tool schedules
**work within a job**. For example, Grove can assign a corpus partition
to a fresh guest. Forge can use timing history to balance its cases
across the CPUs allocated to that guest. Grove checks the results against
the original assignment and verifies teardown before recording a pass.

Projects choose their tools through workflow steps. Forge is an optional
choice for Rust.js alongside direct Cargo and Bun commands. Other projects
can use tools such as Make or Bazel. A workflow that explicitly requests
Forge must declare it as a tool input. Installing Grove or enrolling a
runner requires no Forge installation, shared database or fleet inventory.

Takt, fofa, fleetd, Agent Hub and the existing pool remain references
for studying behavior and measuring results. A clean mini must be able
to join without a checkout of mac-cluster.

Use ordinary foundations such as Git, SSH, TLS libraries, SQLite and macOS
launchd. Keep Rust.js's compiler, tests and expected behavior in Rust.js.
Grove owns the path from enrollment through verified results to publication.
If a Rust.js entry point requires a legacy service, expose a standalone
project command before adopting it. Keep one source of truth for each test.

### Placement

| Host | Responsibility | If unavailable |
| --- | --- | --- |
| MacBook 05 | Daily workspace, CLI, approval, opt-in spare compute on AC | The minis keep checking and recording results. No automatic approval. |
| Mini 04 | Bare Git, Grove coordinator, scheduler, metadata, input bundles and isolated publisher. Advertise spare runner capacity only when healthy. | Local commits continue. Pause writes and publication until recovery. |
| Minis 01–03, 06–09 | Seven general runners for compiler checks, browsers, corpus and mutations | Reassign expired work to a compatible host. |
| Mini 10 | General runner plus a separately stored recovery copy | Alert on backup lag and pause publication if recovery is unverified. |

Use [Grove enrollment](#runner-enrollment) to populate the machine registry.
Host labels above describe placement only. Use runner identities and measured
capabilities for dispatch. Reserve capacity on 04 and drain 10 during backup
if needed. Keep pinned input bundles on 04 with a recovery copy on 10.
Test cold starts with 05 asleep and no access to the laptop's package proxy.

### Storage and coordination

Build a Rust CLI and a single coordinator process. Use stock bare Git over
restricted SSH for objects, refs and transfer. Keep one SQLite database in
WAL mode on local disk for run metadata and a checksummed file store for
logs and reports. No distributed database or custom Git protocol is needed.
Git owns code. Grove stores runner identities, capabilities, leases,
verification and publication records in SQLite. One coordinator makes all
scheduling decisions. Runners never open the database remotely.

| Record | Identity and important fields |
| --- | --- |
| Repository | Stable ID, allowed SSH identities, main ref, configured public destination |
| Run | Repository, old and new object IDs, trusted policy digest, toolchain manifest, check plan, state |
| Runner | Key ID, display name, capabilities, last heartbeat, admission state |
| Task | Run, job kind, shard, exact case membership, resource requirements |
| Lease | Task, runner key ID, generation, expiry, latest heartbeat |
| Attempt | Task, lease generation, worker, timings, exit state, report digest, cleanup state and receipt |
| Publication | Destination, previous public ID, candidate, evidence digest, approver, timestamps, observed remote ID |

## The development loop

1. Keep editing locally. Run a single Rust.js corpus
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

## Runner enrollment

The [fresh worker command](docs/runner-link.md#pair-a-fresh-worker)
implements foreground [pairing](adr/0016-runner-pairing.md) and
[named qualification](adr/0015-compiler-qualification.md). The manual
certificate path remains available. Both use one coordinator home and
explicit dispatch by name. SSH join, persistent services and automatic
placement remain design targets.

[GitHub Actions is the usability baseline](docs/research/runner-onboarding.md).
Support two entry points when adding a second or subsequent Mac.

- **Fresh Mac.** On the controller, choose Add runner (CLI equivalent
  `grove runner add`). Paste the generated installer command into Terminal
  on the mini and confirm the code on the controller.
  No Remote Login, preinstalled Grove CLI or inventory required.
- **Managed Mac.** Run `grove join machine-11.local` on the MacBook using
  existing trusted SSH access.

Show **connected** as soon as registration succeeds. Show preparation
progress and eligible checks separately.
Success means the named mini returned a verified Rust.js result through
Grove's normal job path and proved [cleanup](#disposable-execution). Another idle
Mac cannot satisfy this check.

### Starting conditions

The active coordinator holds a trusted Rust.js snapshot, a signed runner
release and a prepared dependency bundle for the target Mac. The MacBook
has a Grove administrator identity. The mini has completed macOS setup
and has either local Terminal access or trusted SSH access. Report any required macOS consent or
administrator prompt separately. Measure hands-on time and download time
independently.

### Join protocol

1. **Inspect.** For remote join verify the SSH host key. For local join
   generate a command containing the coordinator address, key pin and an
   expiring request ID. Keep credentials out of shell history. Verify the
   bootstrap download against the pin before execution. Both paths detect OS,
   architecture, memory, CPU and free disk. Test access from the mini to the
   pinned Grove endpoint. A failed preflight leaves the mini unchanged.
2. **Install.** Transfer the verified binary over pinned HTTPS or SSH and install
   a launchd service running as a restricted account. Limit changes to
   Grove's service, identity and owned storage. Leave global Git settings,
   agent logins, FileVault, auto-login and power policy alone.
3. **Enroll.** Generate a key on the mini. For local join,
   confirm the matching short code on the controller, bound to the cluster,
   request and runner public key. Expire unused requests after ten minutes.
   For SSH join use the authenticated controller session directly. In either case,
   authorize one short-lived enrollment bound to that public key and cluster.
   The runner connects outbound over TLS, verifies the coordinator identity
   and proves possession of its key. Issue a revocable machine credential
   with access to assigned inputs and results only. No GitHub token, AI
   account, publisher key or permanent controller SSH session is required.
4. **Prepare.** Start a disposable qualification guest with caches off.
   Resolve Rust components and targets from the pinned
   rust-toolchain.toml and dependencies from lockfiles. Use Grove's verified
   artifacts. Report missing prerequisites explicitly. Capture the environment
   digest. Browser capability can become ready later.
5. **Prove.** Allow only a Grove qualification job on this runner. Fetch
   the trusted revision, build Rust.js, run test/corpus/adapter_drops.rs
   through native Rust and generated JavaScript, compare observable behavior
   and return the exact case, revision, environment and result. A mismatch
   leaves the runner ineligible. Destroy the guest on every exit. Grant
   the tested capability only after verified cleanup. Record the proven
   environment digest on the coordinator. Each future job prepares its
   declared tools afresh.
6. **Report.** Print the machine name, eligible work, proof ID, timing and
   any remaining action. A separate coordinator can continue if the
   administering MacBook disconnects after enrollment. Repeating join resumes the same identity.

### Recovery and lifecycle

| Situation | Grove behavior |
| --- | --- |
| Installation interrupted | Revalidate completed stages and resume. Avoid duplicate services or records. |
| Same name with a different key | Stop and require explicit replacement. Never transfer trust by name. |
| Worker cannot reach 04 after launch | Show the failed endpoint, service log and next diagnostic in `grove doctor`. Check macOS Local Network permission. |
| Toolchain or runner version changes | Invalidate affected capabilities and qualify again before dispatch. |
| Optional laptop runner on battery or asleep | Stop taking new work. Expired jobs return to the queue. |
| Retiring a mini | Drain work, revoke credentials, reject late receipts and remove only Grove-owned installation files when requested. |

### Runner acceptance tests

- Start on a clean SSH-ready mini with no fleet tools, manual inventory,
  developer accounts or public network. After staging prerequisites on the coordinator,
  one join command produces a valid result on that exact machine.
- Repeat with Remote Login disabled using the local command. Reject an
  expired request, a mismatched code and reuse of an approved request.
- Repeat join, interrupt installation, reboot the mini and reconnect. Verify
  one identity, one service and a fresh heartbeat. Record any OS unlock step.
- Inject a wrong result, a duplicate name, an expired enrollment and a missed
  heartbeat. None can create an eligible runner or a false pass.
- Remove the browser bundle. Corpus work stays available and browser jobs
  wait. Restore the bundle and qualify browser work separately.
- With 04 coordinating, disconnect the MacBook and verify completion on 04.
- Record time to first verified case, manual interventions, transferred bytes
  and disk consumed for fresh and repeat joins. Check that no project
  toolchain, checkout or mutable job state survived qualification.

## Reusable actions and workflows

The design offers two ways to share a definition in the workflow layer.
Choose based on whether the caller needs to keep working in the same job.

| Question | Action | Reusable workflow |
| --- | --- | --- |
| What is shared? | An ordered sequence of steps | A graph of jobs and dependencies |
| Where is it called? | A step's `uses` | A job's `uses` |
| Who selects the runner? | The enclosing job | Each concrete job in the called workflow |
| What survives? | Guest files and explicitly exported step outputs until job teardown | Declared outputs only after the call succeeds |
| Rust.js example | Prepare the pinned Rust and Bun environment | Run unit tests and type checking concurrently |

A workflow call is a grouping and dependency boundary. It does not occupy
a runner. Each concrete job gets a fresh guest for each attempt. Actions
expand inside that guest. No feature here needs a persistence provider.

### Walk through the example

Read [check.yml](examples/rust-js/.grove/workflows/check.yml) and
[manual.yml](examples/rust-js/.grove/workflows/manual.yml) as files at the
root of a Rust.js checkout. Both call [verify.yml](examples/rust-js/.grove/workflows/verify.yml).
Its two jobs use [prepare/action.yml](examples/rust-js/.grove/actions/prepare/action.yml).
These are design fixtures covering two checks, not the entire Rust.js gate.

```yaml
# Step inside a job
- id: setup
  uses: ./.grove/actions/prepare
  with:
    frozen: true
- run: cargo test --locked
```

```yaml
# Job inside a workflow
jobs:
  checks:
    uses: ./.grove/workflows/verify.yml
    with:
      frozen: true
```

The push example expands into this plan. A manual run omits the report job.

```text
checks/unit     prepare → cargo test --locked → cleanup ─┐
                                                         ├→ checks → report → cleanup
checks/types    prepare → bun run typecheck → cleanup ───┘
```

The two parallel lanes can land on different minis. The report receives
the compiler version from the unit lane. It cannot access either lane's
checkout, installed tools or shell. The CLI can display the report directly
in a future implementation to avoid a guest for simple summaries.

### Version 1 contract

The native schema excludes Marketplace actions, matrices and secret forwarding
in version 1. The [migration reader](#compatibility-boundary) translates
supported GitHub definitions and flags missing planner capabilities.

- **Definition.** Read `.grove/workflows/*.yml` at the pinned source revision.
  `on` declares events. A `call` block opts into reuse and defines the public
  interface. Both may coexist. Calling a workflow ignores its event triggers.
  An action directory has an `action.yml` with `steps` and optional `inputs`
  and `outputs`. All definitions declare `version: 1`.
- **Jobs.** A concrete job declares `runs-on`, `steps` and optional `outputs`.
  A call job declares `uses` and optional `with`. Both can declare `needs`.
  Reject calls mixed with steps, runner selection or output overrides.
  Calls can contain further calls. Actions can call actions only.
- **Steps.** Choose exactly one of `run`, `tools` or action `uses`. The
  workflow planner resolves `tools` from the pinned manifests against
  trusted recipes. The guest installs them for later steps in that job.
  Each run starts a fresh non-interactive shell with fail-fast enabled at
  the caller's checked-out project root. Files persist within a job.
  Shell exports do not. Scope `env` to the run step. Package auxiliary
  action scripts read-only under `GROVE_ACTION_PATH` for the active action.
- **Parameters.** Input names are local to the callee. Support string,
  boolean and integer scalars. Each declaration requires either `required:
  true` or a correctly typed default. Reject unknown, missing or mistyped
  arguments. Bind defaults at plan time. In version 1 `with` takes literals
  or forwarded call inputs. Runtime outputs cannot change plan structure.
- **Expressions.** A whole field may reference `${{ inputs.name }}`,
  `${{ steps.id.outputs.name }}`, `${{ jobs.id.outputs.name }}` or
  `${{ needs.id.outputs.name }}` in the corresponding scope. Restrict step
  references to preceding named steps, workflow exports to direct child
  jobs and dependency reads to direct `needs`. Materialize run inputs as
  environment values, using lowercase booleans. Never interpolate expressions
  into shell source. No arbitrary evaluation or dynamic `uses` values.
- **Outputs.** Give every run step a distinct empty `GROVE_OUTPUT` file.
  Read single-line UTF-8 `name=value` pairs on success, splitting at the first
  equals sign. Reject duplicates, malformed entries and excessive size
  (64 KiB total per step). Step values are strings. Bind declared action
  outputs to a named internal step, job outputs to a named step and call
  outputs to a named job. Fail missing required exports. Use nonsecret
  strings for v1 exports. The coordinator carries them in the run record.
  A file transfer requires a separately declared artifact integration.
- **Failure.** Stop an action on a failed step. Propagate failure to its job
  and the enclosing call. Independent jobs finish for diagnostics. Skip
  dependents on failure. A call succeeds only after every required child
  passes and proves cleanup. Do not expose partial or stale outputs. Retry
  infrastructure failures in a fresh guest with the same pinned plan.
  Cancellation cascades to every descendant. The executor always tears down.

### Resolution, trust and inspection

Start with repository-local reuse. Resolve `./` from the repository root of
the defining file at its pinned revision. Reject path escapes, symlinks
leaving the bundle, duplicate keys and unknown fields. Read trusted workflow
code before dispatch. The coordinator expands the graph, rejects recursive
calls and `needs` cycles, validates declared interfaces and namespaces job
and step IDs by call path. Bound expansion by policy before allocating
machines. Record definition digests, resolved inputs and tool recipes in
the immutable plan. Validate dynamic output presence when the step finishes.

A proposed `grove plan .grove/workflows/check.yml` shows expanded jobs,
source paths, pinned revisions, runner requirements and dependencies.
Keep nested step timings and errors visible, including the original file
and call site. Inputs cannot grant privileges. No implicit secrets,
publisher credentials or host access. Actions in one guest share its trust
boundary. Run differently trusted work in separate jobs.

For **cross-repository reuse** later, accept
`owner/repo/.grove/actions/name@<full-commit-id>` and
`owner/repo/.grove/workflows/name.yml@<full-commit-id>` from approved Grove
repositories. Resolve nested local definitions against that library's pinned
commit while keeping the workspace at the caller's source revision. Vendor
the verified bundle into the plan for offline execution. Forbid moving refs,
implicit credential forwarding and permission escalation. A library update
must be an explicit pin change visible in review.

### Workflow acceptance tests

1. Plan the examples offline. Expect three concrete jobs on push, two on
   manual dispatch and no job for the call itself. Both paths use frozen
   dependencies. Check the compiler string from step to action to job to
   workflow to downstream environment.
2. Call the same workflow twice with different IDs. Verify distinct logs,
   inputs and outputs. Reject cycles, path escapes, wrong call kinds,
   invalid `needs`, wrong types and unknown exports before dispatch.
3. Create a marker in an action. Observe it in the caller's next step and
   verify it is absent in every other job and retry. Disable caches throughout.
4. Fail an internal step or teardown. Check the nested error location,
   blocked report, withheld outputs and cleanup of every allocated guest.

## Scheduling and verification

1. The coordinator expands [workflow calls and actions](#reusable-actions-and-workflows) at the
   pinned revision before allocating any runner. It persists the expected cases and required checks before
   scheduling. Identify tasks by run, kind and shard. Only trusted,
   versioned job definitions may run. A submitter cannot send shell strings.
2. An idle runner requests work over its authenticated connection. Filter
   by readiness, toolchain, platform, free disk and memory pressure. Begin
   with one heavy job per Mac. Prioritize interactive checks, age background
   tasks. Require a clean slot before assigning any work.
3. In a single SQLite transaction, assign a pending task to one runner and
   advance its lease generation. Renew on heartbeats. Reconcile durable
   leases on restart. Requeue expired work and reject stale results.
4. Supply the pinned revision to a fresh execution environment. Run the
   assigned check and stream logs. Destroy the environment on every exit.
   Record runner, revision, toolchain, compiler digest, case IDs, outcomes
   and elapsed time. Accept a pass only after matching the result and
   cleanup receipts to the current lease. Quarantine on uncertain cleanup.
5. Compare the union of completed cases to the plan, accounting for repeated
   controls separately. Reject missing, duplicate or unexpected cases.
   Retry infrastructure failures twice with backoff. Preserve failing tests
   for investigation. A timeout or lost worker never counts as green.

### Rust.js verification

- **Rust.js owns correctness.** Keep the plan aligned with `scripts/push.ts`,
  `scripts/select.ts`, `test/ci.test.ts` and `.github/workflows/check.yml`.
  Move the test-map producer and lookup into the cluster before switching
  origin. A missing, stale or incompatible map selects all. Preserve the
  existing explicit exceptions for local checks. They never waive the full
  verification gate. Adapt CI status reporting to find Grove runs by SHA.
- **Grove partitions the work.** Take the case list from Rust.js at the
  pinned revision. Use deterministic assignments and preserve the project's
  required controls. Never dispatch unreviewed code to trusted runners.
- **Forge can accelerate a job.** It may propose affected tests, reuse
  validated build outputs and balance work within the assigned resources.
  The project's check policy determines required coverage. A cache hit
  or timing record alone cannot satisfy a required check.
- **Grove owns the result.** Record a versioned mapping of every required
  workflow job to an equivalent cluster check. Include formatting, Clippy,
  Cargo, generated std, Bun, browser, Vite, native-vs-JS corpus, mutations,
  React and Wasm where required. Check counts, skips and outputs in shadow
  runs. Ubuntu-specific checks need a validated local Linux VM image on a
  mini or remain explicitly blocked. Verify architecture-sensitive behavior
  before claiming parity. Never equate a macOS pass with Linux coverage.

## Disposable execution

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

### Layers and ownership

| Layer | Owns | Lifetime |
| --- | --- | --- |
| 0. Executor | Create an isolated machine, deliver inputs, run steps, stream results, destroy and verify | One attempt |
| 1. Workflow | Resolve source revision, OS image, tools and dependencies into an immutable plan | One plan per revision and policy |
| 2. Optional persistence | Restore and save named caches, publish and retrieve declared artifacts, connect remote build tools | Independent services and retention policies |

The [workflow planner](#reusable-actions-and-workflows) expands reusable definitions before dispatch.
Dependencies point down. The executor accepts a plan and bounded input and
output streams. It has no cache client, cache key logic, artifact retention
policy or knowledge of Rust.js. Run it with a local test harness supplying
the same bytes as the coordinator. Steps within a job can share writable
state. Each shard, retry and subsequent job gets a new environment.

#### Example without persistence

For a Rust.js corpus check the workflow pins the Git tree, OS image and
toolchain bundle by digest. Resolve Rust components and targets from
`rust-toolchain.toml`, package contents from lockfiles and the Bun version
from project policy. Supply the actual inputs from authoritative sources
on the coordinator so an empty runner works with the internet disconnected. A missing
required input is a provisioning failure. A cache miss must never be one.

Inside the guest install tools, build the compiler, run the native and JS
versions of `adapter_drops.rs` and return their comparison and case receipt.
Discard the checkout, HOME, tools, package downloads, compiler, target
directory, browser data, credentials and temporary files together. Repeating
the same check on the same Mac starts from the original image.

### Execution boundary

M1 uses a fresh ARM64 Linux guest per attempt on Apple Silicon through
[Virtualization.framework](adr/0009-linux-guest.md). The host stages a pinned
Alpine kernel and initramfs with a guest script, tools and input tar. A
dedicated helper owns the VM and exits on supervisor loss. Verify the
owner lock and remove staging files before reusing the slot. A macOS
backend remains future work. Give each attempt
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

### Completion protocol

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

### Optional persistence, after the baseline passes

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

### Acceptance tests before adding cache support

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

## Trust and recovery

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

## Migration from GitHub Actions

**First trial without a rewrite.** Point Grove at the existing Rust.js
checkout. The developer keeps the same working tree, commit IDs and Bun
commands. Evaluate CI while GitHub remains the writer. Move Git hosting
only after the checks work independently. See [ADR 0007](adr/0007-incremental-github-migration.md).

### Proposed operator experience

From the Rust.js root, inspect before qualifying a runner. Shadow and compare remain design targets.

```sh
grove migrate inspect
grove migrate shadow --workflow check.yml --sha HEAD
grove migrate compare --workflow check.yml --sha HEAD
```

[Inspection](adr/0019-workflow-inventory.md) now reads committed Git blobs
without initializing a runner. Its JSON lists source jobs and local
definitions once, with direct references between them. It reports declared
runner labels. Architecture, dynamic outputs and expanded matrices still
need evidence. Rust.js guidance is advisory. No definition is marked
equivalent. Future shadow runs should need no repository edits, runner
labels, new credentials on workers or switch of Git remotes. Report each
run ID so comparison can select it after HEAD moves.

1. **Inspect** reads the pinned tree without executing project code. Follow
   nested workflow calls and local actions. Emit one row per source job with
   file and line, triggers, dependencies, target OS and architecture, matrix,
   permissions, tool inputs, output consumers and proposed disposition.
   Distinguish supported, needs mapping, blocked and intentionally external.
   Show the smallest fix for each blocker. Never count skipped work as passing.
2. **Shadow** runs only approved, side-effect-free checks on Grove with
   disposable guests. Use a read-only snapshot and isolated run namespace.
   No pushes, deployments, releases, issue edits, public status writes,
   production cache writes or secret imports. Use captured event inputs and
   base SHA. Block missing context. An explicit partial trial reports gaps
   and cannot qualify a workflow.
3. **Compare** matches a GitHub run on the same SHA, event, base and inputs
   or accepts a previously captured run bundle. Compare expanded job and
   case IDs, skips, failures, artifacts consumed downstream, platform
   versions, first failure latency, full verdict time and cleanup separately.
   Missing evidence means unknown. A matching green badge alone is insufficient.

### Rust.js inventory

The local tree at [a2ccd87](https://github.com/rust-js-lang/rust-js/tree/a2ccd87cbf9e6fe7a0df36c410ca933eabe9352b/.github)
has 12 workflows, four local composite actions and 80 job definitions before
matrix expansion. Of those jobs, 72 specify ubuntu-latest, seven call other
workflows and one selects its host from a matrix. Nineteen use matrices.
Regenerate the inventory for the actual migration revision.

| Workflows | Proposed treatment |
| --- | --- |
| check.yml, test-map.yml, react-in-rust.yml, readability-passes.yml | Preserve push and path filters. Reproduce selected and full checks and the test-map artifact before switching main. |
| nightly.yml, rustc-tests.yml, crater.yml, qualify.yml | Replay dispatch inputs, schedules, reusable calls, matrix expansion and target platforms. Assign one schedule owner at cutover. |
| cache-prune.yml | Keep with the GitHub cache until retired. Grove cache retention is separate. |
| issue-labels.yml, deploy-guide.yml, publish-npm-crates.yml | Keep external initially. Confirm owner and trigger policy for each. Never replay mutations during shadow runs. |

### Compatibility boundary

The workflow layer accepts either pinned GitHub YAML or native Grove YAML
for a given check. Translate both to the same internal plan. Keep one source
per check and preserve source locations for errors. Store project mappings
and ownership in the coordinator with a versioned digest. Preview changes
before applying them. Do not generate a second editable copy by default.

- Preserve step scripts, working directories, shell behavior, exit status,
  event filters, expressions, conditional steps, needs, concurrency, timeouts
  and matrix semantics where proven. Resolve runtime-dependent matrices only
  from validated upstream outputs with bounds and recorded expansion. Block
  unsupported expressions or dynamic plans until implemented.
- Resolve the four local actions and reusable calls from the exact commit.
  Map approved versions of checkout, setup-node and setup-bun to Grove
  operations with equivalent options. Keep script inputs and source paths
  intact. Reject unknown actions, versions and options with a source location.
- Materialize required files via declared artifact transfers. Preserve names,
  paths, failure behavior and revision identity. Workflows needing this
  integration wait for it. Disable optional cache operations only when the
  miss path works and cache outputs do not alter correctness.
- Validate Linux checks in a compatible disposable Linux guest on the cluster.
  Match OS, CPU architecture and required tools against the reference run.
  A native Apple Silicon pass cannot stand in for an x86 Linux result.
  Unsupported targets stay on GitHub during trials and block offline cutover
  when required. Never silently change runs-on.
- Keep job tokens and secrets out of the plan. Review permissions and
  external side effects explicitly. Use sanitized, trusted run evidence.

### Developer continuity and rollback

Keep `bun run push`, `bun run ci:status`, `bun run ci:check` and
`bun run ci:bless`. Introduce a small provider boundary in Rust.js for
dispatch, status, run history and artifact lookup before switching. Audit
`scripts/ci.ts`, `scripts/artifacts.ts`, `scripts/testMap.ts`,
`scripts/checkFast.ts` and tests that read workflow YAML. Resolve test maps
and blessing patches against the exact revision and provider. Preserve the
full-check fallback for absent maps. Keep existing review of blessing patches.

Promote only after replaying a known failure, a green compiler change and a
path-filtered change without unexplained differences. Rehearse a disconnected
run and rollback. Record previous provider, trigger ownership, Git URLs and
public baseline. Repeating a switch must not duplicate runs or schedules.

Before moving Git, restore the previous CI provider and trigger ownership to
roll back. After moving Git, use the [publication recovery procedure](#failure-handling)
to reconcile unpublished commits first. Never reset worktrees or send private
revisions to GitHub as an automatic fallback. Measure manual edits, commands,
elapsed time and remaining blockers separately for trial and full cutover.

## GitHub publication

Grove main is the development history after cutover. GitHub main is a
delayed public copy of a **prefix of that same history**. One update can
publish hundreds of commits with the same IDs, authors and dates. This is
one-way publication of one branch. It excludes private refs, unrelated
branches, tags, run logs, issues and pull requests.

**Every ancestor of the published commit becomes public**, including deleted
files, intermediate experiments, merge parents, commit messages and author
addresses. Keep private-only material outside publishable history. Never
mirror every ref or squash a weekly batch. Squashing would break shared IDs
and complicate subsequent fast-forwards.

### Cutover checklist

1. Complete the [migration gates](#developer-continuity-and-rollback).
   While GitHub is primary, seed a separate bare Rust.js repository from
   public main and use read-only shadow runs. Do not move existing clones.
2. Test the local check pipeline, map generation, dependency availability,
   Grove's read-only runner fetch path, status lookup and backup recovery. Inventory
   Git LFS, submodules, branch rules, automation identities, release scripts
   and external consumers. Block unsupported object dependencies.
3. Arrange a brief write freeze, finish outstanding pushes, fetch the final
   public main, and compare exact IDs. Record the agreed initial public ID.
   Set Grove as the single write destination for development. Configure
   migrated clones with Grove as origin and GitHub as a fetch-only upstream.
   Update push guards, agent instructions and CI assumptions together.
   Preserve existing worktrees and unpushed commits.
4. Restrict public main to the publisher where supported. Disable force
   pushes and deletion. Check required reviews and status rules before the
   first cycle. If direct fast-forward is prohibited, stop and resolve the
   policy explicitly. Never bypass protection.
5. Identify push-triggered workflows including Check, React, readability and test-map.
   GitHub may run them once for a published batch. Move required work to the
   cluster and review external triggers before cutover. A strict mirror-only
   deployment requires separately disabling or changing external triggers.
   Do not rely on GitHub Actions for Grove verification or scheduling.

### Proposed operating policy

Every seven days a local launchd task on 04 prepares a preview. A missed
interval is picked up after restart. Tu can request an earlier preview.
Only explicit approval of a specific preview authorizes a public write.
This is a proposed cadence, not an installed schedule.

1. Acquire a per-destination lock. Read public main directly from the
   configured URL. Require it to match the last confirmed publication.
   Fetch its objects into a publisher-only repository. Fail closed on
   unreadable or missing refs, unexpected changes or ambiguous state.
2. Freeze the latest fully verified eligible Grove main commit. It must
   descend from the recorded public ID and still belong to Grove main.
   Pin the object until the attempt ends. If unchanged, record a no-op.
   If main is ahead, show exactly what will remain private.
3. Recheck the frozen tree using the required full policy and include
   mutation coverage across the entire unpublished range. Verify receipts
   and restore readiness. Review every new commit and reachable object for
   secrets, private data, workflow changes and unsupported large objects.
   Include the full commit list, net diff, test summary and excluded tail in
   the preview. A clean final diff alone is insufficient.
4. Bind approval to repository, destination, old and new IDs, policy and
   evidence digest. Invalidate it if any of those change. Use a separate
   publisher identity scoped to Rust.js with a short-lived credential.
   Never run project scripts in the publisher account.
5. Re-read public main, validate ancestry again and push the approved SHA
   only. Use an isolated Git configuration, a single fixed destination,
   no follow-tags and no force option. Never push a moving local HEAD.

```sh
# Illustrative Git primitives only. The policy checks above are mandatory.
git merge-base --is-ancestor "$previous" "$candidate" || exit 1
git -c push.followTags=false push "$destination" "$candidate:refs/heads/main"
git ls-remote --exit-code "$destination" refs/heads/main
```

6. Check the returned ID against the candidate before recording success.
   Persist the publication record and timestamp. Track any external workflow
   result separately. A public failure needs a forward fix, not a history
   rewrite.

The ordinary push rejects divergent concurrent updates. A preflight read
alone cannot atomically enforce the expected old ID across a network race.
Keep the publisher the sole writer and serialize its attempts. If other
writers must be supported, require server-side expected-old-ID enforcement
before enabling unattended publication.

### Failure handling

| Observation | Action |
| --- | --- |
| GitHub unavailable | Keep developing locally. Retain the pinned candidate and retry after checking remote state. |
| Push response lost | Read the public ID. Candidate means success, previous means retry after validation, anything else means stop. |
| Public main advanced independently | Freeze publishing. Review the external commits in isolation. Integrate both histories with an explicitly reviewed merge preserving public ancestry, rerun all gates and approve a new baseline and preview. If linear-only rules forbid this, resolve policy before proceeding. |
| Public ref missing or rewritten | Stop. Investigate with the audit log and backup. No automatic creation or overwrite. |
| Public PR arrives | Review separately. Import approved changes into Grove through the normal checks. Avoid merging on GitHub between batches. |
| Sensitive commit found | Block the whole affected range. Rotate exposed credentials if needed. Prepare a reviewed clean unpublished history and revalidate all descendants before another preview. |
| Need to leave Grove | Pause local writes, reconcile both tips, publish the approved outstanding range, verify equality and only then move writers back to GitHub. Keep Grove read-only for recovery. |

A public mirror is optional for future repositories. Each destination gets
its own credentials, history baseline, eligibility policy and approval.

## Delivery order

1. **Start on one Mac.** Pass the local portion of the [single-Mac test](#acceptance-test)
   with a real disposable guest and no other runner.
2. **Join one clean mini.** Pass the [runner acceptance tests](#runner-acceptance-tests)
   and [cleanup tests](#acceptance-tests-before-adding-cache-support)
   with no cache providers before building fleet-wide scheduling.
3. **Measure and shadow.** Run the [migration audit](#proposed-operator-experience).
   Replay the same Rust.js revisions from a read-only
   clone on one, three and nine minis. Measure uncached p50/p95 time to
   first failure and full verdict, queue delay, teardown and missing cases.
   Include a known failing revision, a compiler edit and a small test edit.
4. **Prove independence.** Run with the laptop asleep and GitHub disconnected,
   kill a worker mid-shard, restart the coordinator, restore a backup and
   compare complete receipts against established CI. Block cutover on any
   unexplained discrepancy. Compare with the measurements captured before migration.
5. **Switch one repository.** Follow the [cutover checklist](#cutover-checklist).
   Rehearse two weekly cycles against a disposable destination. Review the
   first real batch manually.
6. **Expand only after measurements.** Add another repository through its own
   check policy and storage namespace. Consider custom Git serving only if
   clone or push timings dominate measured developer wait time.
