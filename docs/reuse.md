# Reusable actions and workflows

Grove proposes two ways to share a definition in the workflow layer.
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

## Walk through the example

Read [check.yml](../examples/rust-js/.grove/workflows/check.yml) and
[manual.yml](../examples/rust-js/.grove/workflows/manual.yml) as files at the
root of a Rust.js checkout. Both call [verify.yml](../examples/rust-js/.grove/workflows/verify.yml).
Its two jobs use [prepare/action.yml](../examples/rust-js/.grove/actions/prepare/action.yml).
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

## Version 1 contract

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

## Resolution, trust and inspection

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

## Comparison and tests

[GitHub Actions](https://docs.github.com/en/actions/concepts/workflows-and-actions/reusing-workflow-configurations)
distinguishes composite actions from reusable job graphs. Its
[workflow calls](https://docs.github.com/en/actions/how-tos/reuse-automations/reuse-workflows)
provide named inputs, outputs and secret passing. Grove keeps the familiar
`uses`, `with` and `needs` layout. It starts with a smaller independent
schema, typed action inputs, visible nested steps and explicit cleanup
gates. Existing GitHub YAML requires translation. Marketplace actions,
matrices and secret forwarding are outside the first version.

Acceptance checks for the future planner and runner:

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
