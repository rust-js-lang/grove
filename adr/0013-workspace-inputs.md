# ADR 0013 — Stage platform-specific workspace dependencies

Accepted · 2026-12-12

## Context

Rust.js typechecks with a platform-specific TypeScript executable and runs
its own test preload against workspace packages. Its formatting and
generated source checks also use Git.

## Alternatives

Copying the Mac's installed modules would transfer Darwin executables,
local settings and arbitrary install output. [npm ci](https://docs.npmjs.com/cli/v11/commands/npm-ci)
requires a different lockfile. [Bun install](https://bun.com/docs/pm/cli/install)
can select Linux, ARM64 and musl while respecting the committed bun.lock.
A clean trial installed 665 packages with lifecycle scripts disabled.

## Decision

Stage package manifests, the lockfile and the three local CLI entry
points into a fresh directory. Bun needs the latter to link workspace
commands. They are never executed while provisioning.
Use pinned Bun with an empty home, frozen lockfile and scripts disabled.
Bundle workspace node_modules trees including relative links that resolve
within the project. Bind the recipe key to the selected files, Bun pin,
install arguments and archive version. Include the actual archive digest
in the run. Install Node 26
in the guest under its own prefix to separate the runtime libraries from
the compiler toolchain. Ship the merged check a Git pack containing only
the selected commit and tree. Construct a shallow, remote-free guest repo
and verify HEAD and the worktree before using Git-based checks.

The Rust.js standard library check invokes Cargo with `-Zbuild-std`.
Vendor the pinned Rust source workspace alongside the project using
[`cargo vendor --sync`](https://doc.rust-lang.org/cargo/commands/cargo-vendor.html).
Its lockfile can select different crate versions from the project.
Allow unstable Cargo features only in the provisioning subprocess that
reads the standard library manifest. Include host and guest pins in
the Cargo index key so older project-only bundles cannot satisfy a run.

Place the sources under `/library/vendor` so Rust.js can recognize
dependency paths when regenerating panic locations. Check the generated
compiler source as well as std/ against HEAD. Provide Cargo and rustc
launchers that accept only the installed `+1.100.0` selector. This lets
the Vite workspace CLI use the pinned tools without rustup downloads.

For both Cargo and Bun, append the recipe key and content SHA-256 to
the finished archive and publish it with a single rename under its key.
Validate both values and strip the trailer before guest delivery. Replacing
a recipe leaves no separate index or orphaned payload. Different recipes
remain available for earlier revisions. Restage after upgrading Grove from
the previous two-file format.

## Consequences

Changes to workspace manifests require staging again. In two observed
installs Bun varied two nested Vitest executable links. Treat the exact
archive SHA-256 as the run input identity. A lockfile alone cannot prove
identical installed module trees. No install hook can
update Git settings in the checkout. Packages requiring postinstall effects
need explicit guest setup. Tests needing history beyond the selected commit
remain out of scope for this snapshot. The module tree and Git objects
are destroyed with the guest. Only pinned inputs and history persist.

[Design](../DESIGN.md#workspace-verification)
