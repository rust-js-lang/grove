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
