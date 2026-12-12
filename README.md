# Grove

Grove aims to make Rust.js development fast and reliable on a single Mac.
One binary runs the coordinator and a local runner. The first milestone is
a real Rust.js check in a disposable environment with verified cleanup and
all caches disabled.

[Add another Mac](DESIGN.md#one-mac-first) to run more jobs in parallel
without changing workflows or Git remotes. For checks that continue when
your laptop sleeps, run the coordinator on an always-on mini.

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
