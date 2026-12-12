# Grove

Grove's first job is to shorten the time from editing Rust.js to knowing the
compiler still generates correct JavaScript. A developer on the MacBook should
be able to run a focused check, land on main, close the lid, and return to a
reproducible result from the minis. A GitHub outage should delay publication
only.

Grove is a standalone Rust project. One binary provides the CLI, coordinator
and runner. The first milestone is adding a mini locally or over SSH
and seeing that specific mini pass a real Rust.js case, destroy its job
environment and prove cleanup with all caches disabled.

**Status** — architecture proposal and an offline Git experiment. No cluster
services are installed and the current Rust.js workflow is unchanged.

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

- [Reusable actions and workflows](docs/reuse.md) shows Rust.js setup shared across jobs and checks shared across triggers.
- [Disposable execution](docs/execution.md) defines cleanup, recovery and optional persistence layers.
- [Runner setup comparison](docs/research/runner-onboarding.md) defines how to benchmark the proposed flow against GitHub Actions, Takt, GitLab and our cluster.
- [Joining a runner](docs/runner.md) defines the first milestone and its acceptance tests.
- [Cluster architecture and rollout](docs/architecture.md) covers placement, development, verification and recovery.
- [Publishing Rust.js](docs/publication.md) describes the weekly checkpoint, divergence handling and cutover.
- Run `sh tests/publication.sh` to simulate two weeks of development, a moving local main, private refs and conflicting public writes. It uses disposable local Git repositories only.

The private **grove** repository contains the platform design and eventually
its code. Rust.js keeps its own Git history. Its GitHub destination remains
[rust-js-lang/rust-js](https://github.com/rust-js-lang/rust-js).
