# Grove

Grove runs trusted Git revisions in disposable Linux ARM64 VMs on an
Apple Silicon Mac. One signed Rust executable contains the CLI, coordinator,
runner and VM helper. The coordinator activates on demand and keeps history
in SQLite. Each runner owns at most one active guest.

## Try Rust.js

Use an Apple Silicon Mac with Virtualization.framework, Xcode Command
Line Tools, Git supporting --no-lazy-fetch and current stable Rust. From a clone of Grove, build and
ad-hoc sign the executable with the virtualization entitlement. A plain
`cargo build` leaves out the signing step.

```sh
./build.sh
export PATH="$PWD/target/release:$PATH"
cd ../rust-js
grove dev
grove plan rust-js
grove run rust-js
grove status 1
grove recover
grove dev
grove run rust-js
grove status 2
```

Use the IDs printed by `run` if history already exists. To install elsewhere,
copy just `target/release/grove` to a directory on PATH. Set `GROVE_HOME`
to an absolute private directory to keep a separate installation. The
default is `~/.grove-local`.

The first `dev` downloads pinned Alpine boot files, libraries and Bun over
HTTPS. It verifies SHA-256 and boots a qualification guest. Subsequent
runs work offline with those immutable inputs. A checksum mismatch stops
execution. Review the pins in [inputs.rs](src/inputs.rs) if upstream files
change. Jobs have no NIC, shared directories, reusable disk or build cache.

The bundled [workflow](profiles/rust-js/.grove/workflows/verify.yml)
checks runtime Option identities and architecture rules at committed HEAD.
It ignores uncommitted edits and leaves Rust.js workflows and remotes alone.
It uses an empty Bun configuration to omit the compiler-building preload.
This covers four standalone test files. The compiler, corpus and full CI
gate remain outside this profile.

## Replay a specific commit

Use the full local commit ID from a previous run or capture it once
before starting a series of checks. Put `--sha` immediately after the
profile name, ahead of case selection and runner options.

```sh
revision=$(git --no-replace-objects rev-parse --verify 'HEAD^{commit}')
grove migrate inspect --sha "$revision"
grove stage rust-js-cases --sha "$revision"
grove plan rust-js-cases --sha "$revision" --shard 2/1024
grove run rust-js-cases --sha "$revision" --shard 2/1024
```

Use trusted revisions only. Branch names, abbreviated IDs and tag objects
are rejected. Without `--sha`, each command resolves HEAD independently.
Grove ignores replacement refs, never switches branches and requires
the selected Git objects locally. A subdirectory invocation selects the
whole repository. A nested repository uses its own Git directory.
SHA-1 and SHA-256 repositories use 40 and 64 hex digits respectively.
Staging can still download dependencies.
Inspection reads raw Git blobs. Execution uses Git archives, including
archive exclusions, and records the archive digest in the manifest.
Replaying uses the installed Grove version and current worker grants.
The [replay notes](docs/research/commit-replay.md) describe the limits.

## Build and verify the Rust.js compiler

From the trusted Rust.js checkout, after building Grove as above, run

```sh
grove stage rust-js-compiler
grove plan rust-js-compiler
grove run rust-js-compiler
```

Use `grove status ID` with the printed run number. This profile requires
a Mac capable of assigning six CPUs and 14 GiB to a Linux VM. Allow several
minutes and a few GiB of free disk. Staging downloads the pinned toolchain
and resolves the committed Cargo.lock with a private, empty Cargo home.
Restage after upgrading Grove or changing Cargo.lock,
serde/Cargo.toml or serde/Cargo.lock. If provisioning is interrupted,
run `grove recover`. A surviving Cargo process can temporarily block
recovery. Retry when it exits. Grove supports the reviewed
Rust 1.100.0 manifest at Rust.js `a2ccd87`. A changed toolchain requires
new pins. See [ADR 0012](adr/0012-offline-compiler.md).

After upgrading to the [GNU comparison target](adr/0023-gnu-native.md),
restage the Rust profiles you use and requalify named workers. The
compiler comparison and corpus tests run native programs on ARM64
glibc. This includes the corpus file in `rust-js-tests` and the workspace
smoke check. Explicit WASI targets are preserved. Rust.js itself still
builds on Alpine.

The job builds the workspace offline, runs `test/corpus/adapter_drops.rs`
natively and runs freshly generated JavaScript with Bun. Both must exit
successfully, print nonempty stdout and agree on stdout and stderr. The
report includes compiler, JS and output hashes. This is one comparison
from the corpus. It does not run the full Rust.js CI workflow.

## Check the Rust.js workspace

From the same checkout, run the typecheck or the combined
[development check](profiles/rust-js/.grove/workflows/development.yml).

```sh
grove stage rust-js-types
grove run rust-js-types

grove stage rust-js-check
grove run rust-js-check
```

Both jobs use the large VM described above. The combined stage includes
the inputs for both individual profiles. Repeat it after changes to
either Cargo.lock, serde/Cargo.toml, bun.lock, package manifests, workspace CLI entry points or
pinned tool inputs. Restage once after upgrading from the two-file bundle
format. Staging needs network access. Bun installs for Linux ARM64 with lifecycle
scripts disabled. Each offline job gets a fresh copy of the modules.

The combined check includes typechecking, formatting, Clippy, Rust tests,
WASI compilation, standard library regeneration checks, the Vite React
build, four Bun test files with project preload and one corpus case.
It verifies a shallow Git snapshot of HEAD inside the guest. It covers a
subset of Rust.js CI. Browser tests, the rest of the corpus and historical
comparisons need additional coverage.

## Run specific Rust.js test files

```sh
grove stage rust-js-tests
grove plan rust-js-tests --file diagnostics.test.ts --file test/emission.test.ts
grove run rust-js-tests --file diagnostics.test.ts --file test/emission.test.ts
```

Restage once after upgrading. The updated Cargo bundle includes the
separate locked workspace that builds serde for compiler tests. Staging
this profile also prepares the other Rust.js workspace profiles.
Bun can generate different executable links on a fresh install even
with the same lockfile. If the modules digest changes, qualify named
workers again with `--workspace` before using them for these tests.

Supply one or more committed top-level `test/NAME.test.ts` files.
Use `--sha` before the first `--file` to pin a revision. Append
`--runner NAME IP:PORT` to use a workspace-qualified worker.
Grove sorts the files, builds the compiler once, and runs one Bun process
per file with project setup. It requires positive, matching test counts
for each file and rejects reported skips, todos, filtering and failures.

Files share a guest for up to one hour with a 2 MiB console limit.
The guest enables loopback for localhost tests and has no external NIC.
Bun output streams directly to the bounded console. A test that prints
its own Bun-style result lines can make verification fail.
Split larger selections across runs. This command runs the files you
name. It does not install browsers, infer affected files, or provide a
full CI verdict. See [targeted test notes](docs/research/targeted-bun.md).

## Select Rust.js corpus cases

Use the same staged inputs as `rust-js-check`. Name files from the
committed test/corpus directory. You can repeat `--case` or take one
numbered shard of the sorted names. Inspect membership before running.

```sh
grove stage rust-js-cases
grove plan rust-js-cases --case adapter_drops.rs --case adapter_size_hints.rs
grove run rust-js-cases --case adapter_drops.rs --case adapter_size_hints.rs
grove plan rust-js-cases --shard 1/64
grove run rust-js-cases --shard 1/64
grove run rust-js-cases --shard 1/64 --with-controls
grove plan rust-js-cases --all
grove run rust-js-cases --all
```

Case names use ASCII letters, digits, underscores, hyphens and periods,
begin with a letter, digit or underscore and end in .rs.

Use `--all` to check every case plus the [harness controls](docs/research/corpus-controls.md).
The controls check snapshot coverage and verify that Rust.js reports
deliberate errors. Append `--with-controls` after the last case or shard
to include them in a smaller run. A plain `--shard 1/1` runs all cases
without controls. Grove checks each planned name exactly once. Renamed
or additional controls require a review of the list in Grove.

The selected names are recorded in the run manifest. The guest builds
the compiler and runs Rust.js's corpus harness. The coordinator checks
the passing titles against the selection. Missing cases and duplicate choices
stop before launch. Use the same `--sha` for every shard in a series. A single guest has one hour for the
selection, including setup. Use smaller shards for long runs.

Append `--parts 2`, `--parts 3` or `--parts 4` after the selection to
divide the sorted cases among fresh guests. Only the first runs requested
controls. Each part needs at least one case. Without a pool the guests
run sequentially and each builds the compiler. On one Mac, keep the
single guest default unless you need separate job deadlines.

```sh
grove plan rust-js-cases --all --parts 2
grove run rust-js-cases --shard 1/64 --with-controls --parts 2
```

To run a selection on a named worker, append `--runner NAME IP:PORT`.
The worker needs a workspace proof and the usual worker connection.
The [selection notes](docs/research/corpus-selection.md) describe
the targeted coverage. Browser tests and uncommitted edits are excluded.

## Inspect CI coverage

From the project checkout, use a Git supporting `--no-lazy-fetch`.

```sh
grove migrate inspect
```

The JSON names the committed revision and excludes uncommitted edits.
It requires local Git objects. It creates no Grove home, runs no steps and
needs no GitHub access. Keep the output private because it includes
workflow configuration. See [the Rust.js inventory](docs/research/workflow-inventory.md).

- `jobs` lists source definitions before matrix expansion. `line` can be
  null for quoted keys or unusual layouts. Runner labels do not prove
  architecture. `reads_outputs` lists literal dot-style references and
  can include mentions in strings. Computed references may be absent.
- Follow `uses` through `workflows` and `actions`. Inspection covers
  top-level YAML workflows in .github/workflows and action.yml or
  action.yaml under .github/actions. References outside these directories
  appear in `unresolved_local_uses` when local. External actions stay
  unexpanded. The command does not evaluate expressions or validate the
  full GitHub schema.
- `disposition` and `next` suggest work based on Rust.js filenames and
  job IDs. They confer no approval to execute a job. Shadow execution and
  comparison remain planned.
- Require regular UTF-8 definitions, string keys and no tags or merges.
  Matching YAML anchor and alias markers are rejected before parsing,
  even inside comments or quoted text. Ordinary path globs and shell
  conjunctions are allowed.
- Limits are 256 definitions, 256 KiB each and 2 MiB total, 1,024 bytes
  per definition path, 50,000 YAML nodes, 1,024 jobs and 4,096 steps.
  Step action references are at most 512 bytes with up to 16 version
  selectors each. Repeated workflow metadata has a separate 4 MiB
  estimated budget. Formatted JSON is limited to 4 MiB. Check exit
  status before consuming output, since interruption during delivery
  can truncate a report.

## Try a second runner process

[Pair a fresh worker](docs/runner-link.md#pair-a-fresh-worker) with
`grove runner add mini-01 --workspace --listen IP:PORT` after staging
`rust-js-check`. Paste the one-use command on the worker and enter its
code on the controller. Both terminals stay open through qualification.
This path has been exercised on one Mac using separate homes.

[Run a plan over loopback](docs/runner-link.md) with separate Grove homes
and an explicit certificate on each side. The worker connects outbound,
receives verified inputs in memory and runs disposable guests. Use
`grove recover --listen IP:PORT WORKER.der` and reconnect the same worker
to reconcile an interrupted assignment.

[Qualify a named worker](docs/runner-link.md#qualify-and-reuse-a-name)
to require a verified compiler result from that key before using
`grove run rust-js --runner NAME IP:PORT`. Use `grove runners` to inspect
proofs and `grove status ID` to see the selected revision and receipt.

## Use more than one runner

[Run the four focused files in parallel](docs/runner-link.md#run-the-focused-files-in-parallel)
with qualified workers. The controller listens on a private IP. Start
each worker in its own terminal. Add `--local` before `--pool` to include
the controller as a runner.

```sh
grove run rust-js-shards --pool 192.168.1.10:47731 mini-01 mini-02
```

Use `grove run rust-js-shards` to run the same plan sequentially on the
MacBook. To [divide the corpus](docs/runner-link.md#divide-the-corpus)
use one workspace-qualified runner per part. For a MacBook and one Mini,
stage the corpus on the controller and connect the Mini as above.

```sh
grove stage rust-js-cases
grove run rust-js-cases --all --parts 2 --local --pool 192.168.1.10:47731 mini-01
```

## Inspect or stop work

- `grove status` lists recent runs. `grove status ID` includes the revision,
  plan digest, job verdicts, runner, lease, logs and teardown evidence.
  A successful attempt must say `cleanup=verified`.
- Use Ctrl-C or `grove cancel ID` from another terminal in the same Grove
  home. A second simultaneous run reports a busy slot.
- After a crash, `grove recover` checks the VM owner lock and removes only
  journaled resources. The next `dev` or `run` also does this. Interrupted work
  needs a new run. Unexpected files or ownership block admission. Inspect
  the reported resources before retrying recovery.
- Keep secrets out of jobs. Trusted scripts run as guest root. Plans and
  bounded console output persist in the private history database.

## Define a check

In a trusted project, commit `.grove/workflows/check.yml` and run
`grove plan check` then `grove run check`. For a shell-only smoke test use

```yaml
version: 1
jobs:
  smoke:
    runs-on: [linux, arm64]
    steps:
      - run: uname -sm
```

The [Rust.js profile](profiles/rust-js/.grove) shows a local reusable
workflow and composite action. The supported tool recipe resolves
`package.json#packageManager` to `bun@1.4.5`. Each concrete job starts
fresh. Steps share files and use separate shells. Pass named strings through
`GROVE_OUTPUT` and direct dependencies. See [the integration fixture](tests/m1.py)
for an end-to-end example. The name `rust-js` selects the built-in profile.

## Verify this build

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
./build.sh
python3 -B tests/m1.py
python3 -B tests/benchmark.py ../rust-js
python3 -B tests/cases.py ../rust-js "${GROVE_HOME:-$HOME/.grove-local}/inputs"
python3 -B tests/pool.py ../rust-js "${GROVE_HOME:-$HOME/.grove-local}/inputs"
python3 -B tests/link.py ../rust-js "${GROVE_HOME:-$HOME/.grove-local}/inputs"
python3 -B tests/compiler.py ../rust-js
python3 -B tests/typecheck.py ../rust-js
python3 -B tests/workspace.py ../rust-js
```

The Python commands require Python 3.9+ for the test harness only.
They copy the binary into temporary installations. See the
[Mac validation report](docs/m1.md) for offline commands and timings.
Persistent worker services, Git hosting and publication are future milestones.

### Optional Forge commands

[Forge](https://github.com/rust-js-lang/forge) runs the tracked
[task graph](forge.json) with your host permissions. Review the commands
first. This graph requires Forge with version 2 manifest support.
Install or update from a sibling Forge checkout with
`cargo install --locked --path ../forge`. Choose one scope from Grove's root.

| Command | Coverage |
|---|---|
| `forge plan . full` | Show task order without running commands |
| `forge check .` | Format, lint and unit tests, matching the direct Mac CI commands |
| `forge watch .` | Repeat check on edits, with provisional results |
| `forge build .` | Check, compile for the native Mac and sign |
| `forge verify .` | Signed build, local publication simulation, interruption test and CLI inspection |
| `forge task . vm` | Verify plus the M1 guest, fault and recovery suite |
| `forge verify . --full` | Verify and M1 plus the integration suites in [local.py](tests/local.py), including single-guest and pooled corpus runs |

Use `forge plan . verify --resources` to inspect host capacity, estimated
reservations and effective Cargo jobs. Forge admits up to four tasks in
a 12 CPU, 24 GiB project budget, reduced on smaller hosts. The three
host Cargo tasks share an exclusive resource and use at most ten build
jobs by default. A lower positive `CARGO_BUILD_JOBS` is respected.
Full verification reserves eight CPUs for the four-small-guest pool
and 16 GiB for the compiler guest plus supporting processes. Hosts below
that budget can still select smaller checks. Allow additional headroom.
These reservations guide scheduling. Grove independently controls VM
size and lifetime. Large guests remain serialized within a Mac account.

Verification and VM scopes require a clean checkout. Use Python 3.9+
and reserve the Mac for VM checks. Run `grove dev` first for VM inputs.
For full verification, point `GROVE_RUST_JS` at a clean Rust.js checkout
(default `../rust-js`) at `a2ccd87cbf9e6fe7a0df36c410ca933eabe9352b`.
From that checkout first run `grove stage rust-js-compiler` and
`grove stage rust-js-check` with the same `GROVE_HOME`. The harness
validates a disposable copy of staged inputs and refuses missing or corrupt
files. The full suite exercises real provisioning and can access the network.
Forge allows 45 seconds for VM task shutdown on interruption. Allow up to four hours for the full run. It uses loopback workers. Hosted Actions and
physical machines are separate checks.

Read `forge json .` for task exits and log paths. Logs include the signed
binary digest, fixture revision for full runs and suite timings.
Interrupted runs require checking helper processes and temporary homes
before retrying, especially after forced termination. The direct commands
above remain available without Forge.

To test just the orchestration, run
`python3 -EBu tests/forge.py ../forge/target/release/forge ../rust-js "${GROVE_HOME:-$HOME/.grove-local}"`.
It runs the real graph and input validation in a temporary clone with
recording substitutes for the long suites. It checks ordering, early and
late failure propagation and cleanup. Its results cover routing only.

## Project guide

- [DESIGN.md](DESIGN.md) is the current design for the entire project.
- [Migration from GitHub Actions](DESIGN.md#migration-from-github-actions) describes a trial with no repository changes and a staged cutover.
- [Architecture decision records](adr/README.md) track decisions and their trade-offs over time.
- [Self-hosted Git and CI comparison](docs/research/self-hosted-git.md) evaluates the alternatives against Rust.js and the Mac cluster.
- [Runner setup research](docs/research/runner-onboarding.md) compares GitHub Actions, Takt, GitLab and the existing cluster.
- [Rust.js workflow examples](examples/rust-js/.grove) illustrate the proposed syntax.

Run `sh tests/publication.sh` to simulate two weeks of Git publication using
disposable local repositories. The experiment covers private refs, a moving
local main and conflicting public writes.

## GitHub Actions

Pushes to main and pull requests run the Mac unit tests and a focused
Linux ARM64 smoke test. To run the complete hosted corpus integration,
choose **Actions → Grove → Run workflow** on main or use

```sh
gh workflow run grove.yml --ref main
```

Four Linux ARM64 jobs independently build the locked public Rust.js
revision in the workflow and each run one quarter of the corpus. Two additional
jobs run workspace checks, compare native and JavaScript output, and
exercise 592 compiler tests across six files. A Mac
job checks the transcripts against Grove's plan. All jobs and the
verifier must pass. Receipt artifacts expire after one day. See the
[hosted verification notes](docs/research/hosted-verification.md) for
the boundary between these checks and the local disposable VM tests.

## License

[MIT](LICENSE)
